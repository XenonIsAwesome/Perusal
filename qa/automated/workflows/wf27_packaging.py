"""WF-27: the QA build script from a clean clone, the packages and the extension. Packages are unpacked into the sandbox,
never installed. Step 3 (reading the workflow document as a new agent) is a person's judgement."""

import os
import re
import shutil
import subprocess

from harness.context import workflow

PERUSAL = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", ".."))
LAUNCH = "timeout {seconds} xvfb-run -a {binary} {arg} < /dev/null; code=$?; echo exit $code; test $code = 124"


@workflow("WF-27", forge=True)
def packaging_and_qa_build(ctx):
    """Steps 1 and 2."""
    # a release build needs the Rust installation of whoever runs this, which the sandboxed HOME hides
    real = os.path.expanduser("~")
    target = os.path.join(PERUSAL, "target")
    build = {"CARGO_HOME": os.environ.get("CARGO_HOME", os.path.join(real, ".cargo")),
             "RUSTUP_HOME": os.environ.get("RUSTUP_HOME", os.path.join(real, ".rustup")),
             "CARGO_TARGET_DIR": target}
    clone = os.path.join(ctx.sandbox, "perusal-clone")
    subprocess.run(["git", "clone", "-q", PERUSAL, clone], check=True)
    real_db = os.path.join(ctx.env["XDG_DATA_HOME"], "perusal", "perusal.sqlite")

    def shell(step, label, script, **kwargs):
        kwargs.setdefault("timeout", 3600)
        kwargs.setdefault("cwd", clone)
        kwargs.setdefault("env", build)
        return ctx.shell(step, label, script, **kwargs)

    # step 1
    out = shell(1, "qa build", "scripts/qa-build.sh HEAD --db fresh 2>&1 | grep -v '^[0-9a-f]\\{7,\\} ' | tail -n 30", expect=[r"== QA build"])
    database = re.search(r"database\s*:\s*(\S+)", out).group(1)
    ctx.check(database != real_db and not os.path.exists(real_db), "the QA build touched the real database")
    release = os.path.join(target, "release")
    with_db = {"PERUSAL_DB": database}
    ctx.shell(1, "desktop opens the request", LAUNCH.format(binary=f"{release}/perusal", arg=ctx.url(1),
                                                     seconds=45),  # the app clones the request from the host first
              env=with_db, timeout=120, expect=[r"exit 124"])
    # the database was empty, so the request in it is the desktop app's doing
    cli = f"{release}/perusal-cli"  # the build's own, not the harness's
    ctx.shell(1, "what the desktop opened", f"{cli} review list", env=with_db,
              expect=[rf"[#!]{ctx.forge.number(1)}\b|perusal-corpus"])
    ctx.shell(1, "cli opens the request", f"{cli} review open {ctx.url(1)}", env=with_db, timeout=300,
              expect=[r"opened|reopened"])

    # step 2: the scripts write to target/ of their checkout
    os.symlink(target, os.path.join(clone, "target"))
    prebuilt = dict(build, PERUSAL_PREBUILT="1")
    # nothing an earlier build left may stand in for what this one makes
    stale = f"rm -rf {target}/perusal_*.deb {target}/perusal-*.rpm {target}/Perusal.AppDir {target}/deb-root"
    subprocess.run(["sh", "-c", stale], check=True)
    for kind in ("deb", "rpm", "appimage", "flatpak"):
        shell(2, f"build {kind}", f"packaging/build-{kind}.sh > {kind}.log 2>&1; code=$?; tail -n 15 {kind}.log; "
              "exit $code", env=prebuilt)
    shell(2, "build extension", "extension/build.sh", expect=[r"perusal-chromium\.zip", r"perusal-firefox\.zip"])

    for kind, unpack in (("deb", "dpkg-deb -x target/perusal_*_amd64.deb {into}"),
                         ("rpm", "cd {into} && rpm2cpio \"$(ls {clone}/target/perusal-*.rpm | tail -n 1)\" | cpio -idm")):
        if kind == "rpm" and not shutil.which("rpmbuild"):
            ctx.note(2, "rpm", "rpmbuild is not installed here")
            continue
        into = os.path.join(ctx.sandbox, f"unpacked-{kind}")
        os.makedirs(into)
        shell(2, f"unpack {kind}", unpack.format(into=into, clone=clone) + f" && ls {into}/usr/bin")
        ctx.shell(2, f"{kind} cli starts", f"{into}/usr/bin/perusal-cli --version")
        ctx.shell(2, f"{kind} app starts", LAUNCH.format(binary=f"{into}/usr/bin/perusal", arg="", seconds=8), timeout=60,
                  expect=[r"exit 124"])
    if not shutil.which("appimagetool"):
        ctx.note(2, "appimage image", "appimagetool is not installed: only the AppDir was made")
        ctx.shell(2, "appdir starts", LAUNCH.format(binary=f"{target}/Perusal.AppDir/AppRun", arg="", seconds=8), timeout=60,
                  expect=[r"exit 124"])
    if not shutil.which("flatpak-builder"):
        ctx.note(2, "flatpak", "flatpak-builder is not installed: no Flatpak was built or started")
    ctx.note(2, "browser extension", "loading the zips into a browser is not automated here")
    ctx.note(3, "workflow document", "whether docs/cli-workflow.md is enough to work from is a person's judgement")
