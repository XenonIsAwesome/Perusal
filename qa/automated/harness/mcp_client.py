"""A minimal MCP client, run as a recorded command: `python3 -m harness.mcp_client SCRIPT.json -- perusal-cli mcp ...`.

SCRIPT.json is `{"elicit": true|false, "steps": [...]}`; a step is `{"method": ..., "params": {...}}`, optionally with
`"answer": "accept"|"decline"` for the server's confirmation prompt and `"before_answer": [argv]` run while it waits.
Each exchange is printed in short. Anything on the server's standard output that is not JSON-RPC ends the run."""

import json
import subprocess
import sys

LIMIT = 1200


def short(value):
    text = json.dumps(value, sort_keys=True)
    return text if len(text) <= LIMIT else text[:LIMIT] + f" ... ({len(text)} characters)"


def answer_of(result):
    """What matters of a reply: a tool's envelope, or the names of a list."""
    if "structuredContent" in result:
        return ("isError " if result.get("isError") else "") + short(result["structuredContent"])
    for key, name in (("tools", "name"), ("resources", "uri"), ("prompts", "name")):
        if key in result:
            return f"{len(result[key])} {key}: " + " ".join(item[name] for item in result[key])
    return short(result)


class Server:
    def __init__(self, argv):
        self.process = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.ident = 0

    def send(self, message):
        self.process.stdin.write(json.dumps({"jsonrpc": "2.0", **message}) + "\n")
        self.process.stdin.flush()

    def read(self):
        line = self.process.stdout.readline()
        if not line:
            sys.exit("the server closed its output")
        message = json.loads(line)  # anything else on stdout is a failure
        if message.get("jsonrpc") != "2.0":
            sys.exit(f"not JSON-RPC: {line[:200]}")
        return message

    def call(self, method, params, step):
        self.ident += 1
        self.send({"id": self.ident, "method": method, "params": params})
        while True:
            message = self.read()
            if message.get("method") == "elicitation/create":
                print(f"< asks: {short(message['params'].get('message'))}")
                if step.get("before_answer"):
                    subprocess.run(step["before_answer"], check=True, capture_output=True)
                    print(f"  (meanwhile: {' '.join(step['before_answer'])})")
                said = step.get("answer", "decline")
                print(f"> the person answers: {said}")
                content = {"post": True} if said == "accept" else {}
                self.send({"id": message["id"], "result": {"action": said, "content": content}})
            elif message.get("id") == self.ident:
                return message


def main(argv):
    with open(argv[0]) as handle:
        script = json.load(handle)
    server = Server(argv[argv.index("--") + 1:])
    capabilities = {"elicitation": {}} if script.get("elicit") else {}
    server.call("initialize", {"protocolVersion": "2025-06-18", "capabilities": capabilities,
                               "clientInfo": {"name": "qa", "version": "1"}}, {})
    server.send({"method": "notifications/initialized"})
    for step in script["steps"]:
        params = step.get("params", {})
        shown = f"{params.get('name')} {short(params.get('arguments', {}))}" if step["method"] == "tools/call" \
            else short(params) if params else ""
        print(f"> {step['method']} {shown}".rstrip())
        reply = server.call(step["method"], params, step)
        if "error" in reply:
            print(f"< error {short(reply['error'])}")
        else:
            print(f"< {answer_of(reply['result'])}")
            if step.get("save"):
                with open(step["save"], "w") as handle:
                    json.dump(reply["result"].get("structuredContent"), handle)
    server.process.stdin.close()
    server.process.wait(timeout=60)


if __name__ == "__main__":
    main(sys.argv[1:])
