"""The local corpus fixture: perusal-corpus rebuilt offline by its own `scripts/corpus.py build`.

Every `corpus/...` branch of the fake project is rebuilt with the same SHAs as on the host, so local-branch workflows
need no network and no token. The checkout given is never written to: the build runs on a copy in the cache.
"""

import os
import shutil
import subprocess
import sys

URL = "https://github.com/XenonIsAwesome/perusal-corpus"


class CorpusError(Exception):
    pass


def git(cwd, *args):
    done = subprocess.run(["git", "-C", cwd, *args], capture_output=True, text=True)
    if done.returncode:
        raise CorpusError(f"git {' '.join(args[:3])}: {done.stderr.strip()}")
    return done.stdout.strip()


class Corpus:
    def __init__(self, cache, source=None):
        self.cache = os.path.abspath(cache)
        self.source = os.path.abspath(source) if source else os.path.join(self.cache, "perusal-corpus")
        self.cloned = source is None
        self.built = os.path.join(self.cache, "build", ".build", "corpus.git")

    def checkout(self):
        """The perusal-corpus checkout: the one given, or a clone in the cache (needs the network once)."""
        if os.path.isfile(os.path.join(self.source, "scripts", "corpus.py")):
            return self.source
        if not self.cloned:
            raise CorpusError(f"{self.source} is not a perusal-corpus checkout (no scripts/corpus.py)")
        os.makedirs(self.cache, exist_ok=True)
        done = subprocess.run(["git", "clone", "--quiet", URL, self.source], capture_output=True, text=True)
        if done.returncode:
            raise CorpusError(f"cannot clone {URL}: {done.stderr.strip()}; pass --corpus <checkout>")
        return self.source

    def build(self):
        """The bare repository holding the whole fake history; rebuilt when the checkout's scripts change."""
        source = self.checkout()
        stamp_file = os.path.join(self.cache, "build", "stamp")
        stamp = f"{source} {git(source, 'rev-parse', 'HEAD')} {git(source, 'status', '--porcelain')} {git(source, 'diff', 'HEAD')}"
        if os.path.isdir(self.built) and os.path.isfile(stamp_file):
            with open(stamp_file) as handle:
                if handle.read() == stamp:
                    return self.built
        work = os.path.join(self.cache, "build")
        shutil.rmtree(work, ignore_errors=True)
        for name in ("scripts", "fixtures"):
            shutil.copytree(os.path.join(source, name), os.path.join(work, name))
        shutil.copy(os.path.join(source, "refs.lock"), work)
        done = subprocess.run([sys.executable, "-B", os.path.join(work, "scripts", "corpus.py"), "build"],
                              capture_output=True, text=True)
        if done.returncode:
            raise CorpusError(f"corpus.py build failed: {done.stderr.strip() or done.stdout.strip()}")
        with open(stamp_file, "w") as handle:
            handle.write(stamp)
        return self.built

    def clone(self, directory):
        """A working clone with every corpus branch as a local branch (`corpus/trunk`, `corpus/pr/<slug>`, ...)."""
        bare = self.build()
        done = subprocess.run(["git", "clone", "--quiet", "--no-checkout", bare, directory],
                              capture_output=True, text=True)
        if done.returncode:
            raise CorpusError(f"cannot clone the fixture: {done.stderr.strip()}")
        for ref in git(directory, "for-each-ref", "--format=%(refname)", "refs/remotes/origin/corpus").splitlines():
            git(directory, "branch", "--quiet", "--force", ref.removeprefix("refs/remotes/origin/"), ref)
        git(directory, "symbolic-ref", "HEAD", "refs/heads/corpus/trunk")
        git(directory, "reset", "--quiet", "--hard")
        return directory
