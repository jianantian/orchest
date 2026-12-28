"""Run real AgentRun consumers against deterministic loopback SSE and MCP servers."""

import copy
import csv
import json
import subprocess
import sys
import tempfile
import threading
from collections import Counter
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

tool = "record_probe"
args = {"nonce": "test-value"}
enc = json.dumps
raw = enc(args)
usage = {"input_tokens": 5, "output_tokens": 2}


def chat(d, reason=None, index=0):
    return {"choices": [{"index": index, "delta": d, "finish_reason": reason}]}


def call(text):
    return {
        "tool_calls": [
            {
                "index": 0,
                "id": "c1",
                "type": "function",
                "function": {"name": tool, "arguments": text},
            }
        ]
    }


def ev(t, **kw):
    return dict(type=t, **kw)


def mdelta(reason):
    return ev("message_delta", delta={"stop_reason": reason}, usage=usage)


def block(t, **kw):
    return ev("content_block_" + t, index=0, **kw)


def item(i, **kw):
    return ev("response." + i, output_index=0, **kw)


def end(items):
    return ev(
        "response.completed",
        response={"id": "r1", "status": "completed", "output": items, "usage": usage},
    )


def message(t, **kw):
    return ev("message", role="assistant", content=[ev("output_text", text=t)], **kw)


fn = ev(
    "function_call",
    id="fc1",
    name=tool,
    call_id="c1",
    arguments=raw,
    status="completed",
)


def start():
    return ev(
        "message_start", message={"id": "m1", "stop_reason": None, "usage": usage}
    )


def baseline(api):
    if api == "chat":
        return [
            chat(call(raw)),
            chat({}, "tool_calls"),
            {"choices": [], "usage": {"prompt_tokens": 5, "completion_tokens": 2}},
            "[DONE]",
        ]
    if api == "msg":
        return [
            start(),
            block("start", content_block=ev("tool_use", id="c1", name=tool, input={})),
            block("delta", delta=ev("input_json_delta", partial_json=raw)),
            block("stop"),
            mdelta("tool_use"),
            ev("message_stop"),
        ]
    return [
        item(
            "output_item.added", item={**fn, "status": "in_progress", "arguments": ""}
        ),
        item("function_call_arguments.delta", item_id="fc1", delta=raw),
        item("function_call_arguments.done", item_id="fc1", name=tool, arguments=raw),
        item("output_item.done", item=fn.copy()),
        end([fn.copy()]),
    ]


def reply(api):
    if api == "chat":
        return [chat({"content": "done"}, "stop"), "[DONE]"]
    if api == "msg":
        return [
            start(),
            block("start", content_block=ev("text", text="")),
            block("delta", delta=ev("text_delta", text="done")),
            block("stop"),
            mdelta("end_turn"),
            ev("message_stop"),
        ]
    return [ev("response.output_text.delta", delta="done"), end([message("done")])]


def wire(api, events):
    buf = ""
    for e in events:
        label = None
        if isinstance(e, tuple):
            label, e = e
        elif api != "chat":
            label = e.get("type")
        if label:
            buf += "event: " + label + "\n"
        buf += "data: " + (enc(e) if not isinstance(e, str) else e) + "\n\n"
    return buf


def cases(api):
    b = baseline(api)
    yield "valid", "allow", b
    yield "choice_none", "reject", b
    yield "choice_required", "reject", reply(api)
    yield "choice_named", "reject", json.loads(enc(b).replace(tool, "other_tool"))
    yield "empty_error", "reject", b[:-1] + [("error", "")] + b[-1:]
    yield (
        "duplicate_envelope",
        "reject",
        [(None, '{"error":{},"error":null,' + enc(b[0])[1:])] + b[1:],
    )
    # Repeating identical stops and moving optional usage are compatible.
    compatible = {
        "chat": {"drop_2", "duplicate_1", "duplicate_2", "swap_1", "swap_2"},
        "msg": {"drop_0", "duplicate_4"},
        "resp": {"drop_2"},
    }[api]
    for i in range(len(b)):
        yield f"cut_{i}", "reject", b[:i]
        err = ev("error", error=ev("invalid_request_error", message="stop"))
        yield f"error_{i}", "reject", b[:i] + [err] + b[i:]
        yield f"generic_error_{i}", "reject", b[:i] + [("message", err)] + b[i:]
        yield (
            f"drop_{i}",
            "allow" if f"drop_{i}" in compatible else "reject",
            b[:i] + b[i + 1 :],
        )
        if i < len(b) - 1:
            yield (
                f"duplicate_{i}",
                "allow" if f"duplicate_{i}" in compatible else "reject",
                b[: i + 1] + b[i:],
            )
            yield (
                f"swap_{i}",
                "allow" if f"swap_{i}" in compatible else "reject",
                b[:i] + [b[i + 1], b[i]] + b[i + 2 :],
            )
    if api == "chat":
        for r in ["length", "stop", "content_filter"]:
            for i in [1, 2]:
                yield f"{r}_{i}", "reject", b[:i] + [chat({}, r)] + b[i:]
        yield "cross_choice", "reject", [b[0], chat({}, "tool_calls", 1)] + b[2:]
        yield (
            "same_choice_twice",
            "reject",
            [b[0], {"choices": b[1]["choices"] + chat({}, "length")["choices"]}]
            + b[2:],
        )
        yield (
            "different_chunk_id",
            "reject",
            [dict(id="a", **b[0]), dict(id="b", **b[1])] + b[2:],
        )
        yield (
            "bad_call_type",
            "reject",
            [
                chat(
                    {
                        "tool_calls": [
                            {
                                "index": 0,
                                "id": "c1",
                                "type": "custom",
                                "function": {"name": tool, "arguments": raw},
                            }
                        ]
                    }
                )
            ]
            + b[1:],
        )
        yield "refusal", "reject", [chat({"refusal": "no"})] + b
        yield "late_call", "reject", [b[1], b[0]] + b[2:]
        yield "same_frame_finish", "allow", [chat(call(raw), "tool_calls")] + b[2:]
        for index in [0, -1, "wrong", 1]:
            tail = {"index": index, "function": {"arguments": raw[5:]}}
            yield (
                "split_index_" + str(index),
                "allow" if index == 0 else "reject",
                [chat(call(raw[:5])), chat({"tool_calls": [tail]})] + b[1:],
            )
    if api == "msg":
        for r in ["refusal", "max_tokens", "end_turn"]:
            for i in [4, 5]:
                yield f"{r}_{i}", "reject", b[:i] + [mdelta(r)] + b[i:]
        yield (
            "start_refused",
            "reject",
            [ev("message_start", message={"stop_reason": "refusal", "usage": usage})]
            + b[1:],
        )
        yield "late_call", "reject", [b[0], b[4]] + b[1:4] + b[5:]
        for t in ["text_delta", "thinking_delta", "signature_delta"]:
            yield (
                "wrong_" + t,
                "reject",
                b[:2]
                + [block("delta", delta=ev(t, text=raw, thinking=raw, signature="a"))]
                + b[3:],
            )
        yield "bad_index", "reject", b[:2] + [dict(b[2], index=2)] + b[3:]
        yield (
            "mixed_inputs",
            "reject",
            [
                b[0],
                block(
                    "start",
                    content_block=ev(
                        "tool_use", name=tool, id="c1", input={"nonce": "other"}
                    ),
                ),
            ]
            + b[2:],
        )
        yield "two_starts", "reject", b[:4] + [start()] + b[4:]
        yield (
            "conflicting_label",
            "reject",
            b[:4] + [("ping", mdelta("refusal"))] + b[4:],
        )
        yield (
            "split_json",
            "allow",
            b[:2]
            + [
                block("delta", delta=ev("input_json_delta", partial_json=x))
                for x in (raw[:5], raw[5:])
            ]
            + b[3:],
        )
        yield (
            "full_input",
            "allow",
            [
                b[0],
                block(
                    "start",
                    content_block=ev("tool_use", name=tool, id="c1", input=args),
                ),
            ]
            + b[3:],
        )
    if api == "resp":
        yield (
            "early_arguments_done",
            "reject",
            [b[0], dict(b[2], arguments=""), b[1]] + b[3:],
        )
        yield (
            "phase_leak",
            "allow",
            b[:-1] + [end([fn, message("a", phase="commentary"), message("b")])],
        )
        for stage in ["delta", "done"]:
            for i in [0, 4]:
                yield (
                    f"refusal_{stage}_{i}",
                    "reject",
                    b[:i]
                    + [
                        ev(
                            "response.refusal." + stage,
                            output_index=1,
                            delta="no",
                            refusal="no",
                        )
                    ]
                    + b[i:],
                )
        for pos in [0, 3, 4]:
            for field, value in [
                ("status", "incomplete"),
                ("call_id", "other"),
                ("name", "other"),
                ("id", "fc2"),
                ("arguments", '{"nonce":"other"}'),
            ]:
                v = copy.deepcopy(b)
                (v[pos]["item"] if pos != 4 else v[pos]["response"]["output"][0])[
                    field
                ] = value
                yield f"item_{pos}_{field}", "reject", v
        for pos, key, val in [
            (1, "item_id", "other"),
            (2, "item_id", "other"),
            (2, "name", "other"),
            (2, "arguments", "{}"),
            (1, "output_index", 1),
        ]:
            v = copy.deepcopy(b)
            v[pos][key] = val
            yield f"args_{pos}_{key}", "reject", v
        yield (
            "failed_response",
            "reject",
            b[:-1] + [ev("response.failed", response={"status": "failed"})],
        )
        yield (
            "incomplete_response",
            "reject",
            b[:-1] + [ev("response.incomplete", response={"status": "incomplete"})],
        )
        yield (
            "split_json",
            "allow",
            [b[0], dict(b[1], delta=raw[:5]), dict(b[1], delta=raw[5:])] + b[2:],
        )
        yield "omitted_done", "allow", b[:2] + b[3:]

    for defect in [
        "valid_pair",
        "bad_json",
        "array",
        "duplicate_id",
        "wrong_association",
        "no_required_field",
        "unknown",
    ]:
        name = "missing_tool" if defect == "unknown" else tool
        cid = "c1" if defect == "duplicate_id" else "c2"
        text = {"bad_json": '{"nonce":', "array": "[]", "no_required_field": "{}"}.get(
            defect, raw
        )
        if api == "chat":
            other = call(text)
            other["tool_calls"][0]["function"]["name"] = name
            other["tool_calls"][0].update(id=cid, index=1)
            vals = [b[0], chat(other, index=int(defect == "wrong_association"))] + b[1:]
        elif api == "msg":
            mid = copy.deepcopy(b[1:4])
            for ent in mid:
                ent["index"] = int(defect != "wrong_association")
            mid[0]["content_block"].update(id=cid, name=name)
            mid[1]["delta"]["partial_json"] = text
            vals = b[:4] + mid + b[4:]
        else:
            second = {
                **fn,
                "name": name,
                "id": "fc1" if defect == "wrong_association" else "fc2",
                "call_id": cid,
                "arguments": text,
            }
            mid = copy.deepcopy(b[:4])
            for ent in mid:
                ent["output_index"] = 1
            mid[0]["item"] = {**second, "arguments": "", "status": "in_progress"}
            mid[1].update(delta=text, item_id=second["id"])
            mid[2].update(name=name, arguments=text, item_id=second["id"])
            mid[3]["item"] = second
            vals = b[:4] + mid + [end([fn, second])]
        if defect == "valid_pair":
            yield "parallel_disabled", "reject", vals
        yield "two_" + defect, "pair" if defect == "valid_pair" else "reject", vals
    for value in [
        "{}",
        '{"nonce":null}',
        '{"nonce":3}',
        '{"nonce":"one","nonce":"two"}',
    ]:
        vals = copy.deepcopy(b)
        if api == "chat":
            vals[0] = chat(call(value))
        if api == "msg":
            vals[2]["delta"]["partial_json"] = value
        if api == "resp":
            vals[1]["delta"] = vals[2]["arguments"] = value
            vals[3]["item"]["arguments"] = vals[4]["response"]["output"][0][
                "arguments"
            ] = value
        yield (
            "schema_"
            + {"{}": "empty", '{"nonce":null}': "null", '{"nonce":3}': "number"}.get(
                value, "duplicate_key"
            ),
            "reject",
            vals,
        )
    if api == "msg":
        yield (
            "overshadow_error",
            "reject",
            b[:-1] + [("message_stop", ev("error", error=ev("invalid_request_error")))],
        )
        yield (
            "block_id_mismatch",
            "reject",
            b[:3]
            + [
                dict(
                    b[3],
                    content_block=ev("tool_use", id="other", name="wrong", input=args),
                )
            ]
            + b[4:],
        )
    if api == "resp":
        yield (
            "wrong_response_id",
            "reject",
            [ev("response.created", response={"id": "r2", "status": "in_progress"})]
            + b,
        )
        yield "failed_label", "reject", b[:-1] + [("response.failed", b[-1])]
        yield (
            "stale_error",
            "reject",
            b[:-1]
            + [
                dict(
                    b[-1],
                    response=dict(b[-1]["response"], error={"code": "server_error"}),
                )
            ],
        )
        yield "duplicate_arguments_done", "reject", b[:3] + b[2:]
    if api == "chat":
        yield "stop_label_error", "reject", b[:-1] + [("error", "[DONE]")]
        yield (
            "late_nonempty_text",
            "reject",
            b[:2] + [chat({"content": "more"})] + b[2:],
        )


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def send(self, data, mime="application/json"):
        data = data.encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Content-Type", mime)
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        self.send(
            enc(
                {
                    "data": [
                        {
                            "id": "fixture",
                            "capabilities": {"tools": {"supported": True}},
                            "api": {
                                "responses": {},
                                "messages": {},
                                "chat-completions": {},
                            },
                        }
                    ]
                }
            )
        )

    def do_POST(self):
        q = json.loads(self.rfile.read(int(self.headers["content-length"])))
        s = self.server
        if self.path == "/mcp":
            method = q["method"]
            if method == "tools/call":
                s.calls.append(q["params"])
                result = {"content": [ev("text", text="readback-42")]}
            elif method == "tools/list":
                result = {
                    "tools": [
                        {
                            "name": tool,
                            "description": "record",
                            "inputSchema": {
                                "type": "object",
                                "properties": {"nonce": {"type": "string"}},
                                "required": ["nonce"],
                            },
                        }
                    ]
                }
            else:
                result = {}
            self.send(enc({"jsonrpc": "2.0", "id": q.get("id"), "result": result}))
        else:
            s.requests.append(q)
            self.send(
                s.first if len(s.requests) == 1 else wire(s.api, reply(s.api)),
                "text/event-stream",
            )


def tool_results(api, messages):
    if api == "resp":
        results = [
            (m["call_id"], m["output"])
            for m in messages
            if m.get("type") == "function_call_output"
        ]
    elif api == "chat":
        results = [
            (m["tool_call_id"], m["content"])
            for m in messages
            if m.get("role") == "tool"
        ]
    else:
        results = [
            (part["tool_use_id"], part["content"])
            for m in messages
            for part in m["content"]
            if isinstance(part, dict) and part["type"] == "tool_result"
        ]
    return results


def run(s, api, backend, label, kind, stream):
    s.api = api
    s.first = wire(api, stream)
    s.requests = []
    s.calls = []
    with tempfile.TemporaryDirectory() as wd:
        r = subprocess.run(
            [sys.argv[2], api, str(s.server_port), backend, label],
            cwd=wd,
            env={"NO_PROXY": "*", "no_proxy": "*"},
            capture_output=True,
            text=True,
            timeout=30,
            check=False,
        )
        if r.returncode:
            raise RuntimeError(r.stderr)
        events = [json.loads(l) for l in r.stdout.splitlines()]
        j = Path(wd) / "journal"
        writes = (
            [json.loads(l) for l in j.read_text().splitlines()] if j.exists() else []
        )
        actual = writes + [c["arguments"] for c in s.calls]
        names = Counter(k for e in events for k in e)
        if not s.requests or names["RunCompleted"] + names["RunFailed"] != 1:
            raise AssertionError((api, backend, label, events))
        record = {
            "api": api,
            "backend": backend,
            "case": label,
            "expect": kind,
            "requests": len(s.requests),
            "approval": names["ApprovalRequested"],
            "dispatch": names["ToolDispatched"],
            "effects": len(actual),
            "input_ok": actual == [args] * (2 if kind == "pair" else 1),
            "completed": names["RunCompleted"],
        }
        if kind == "reject":
            ok = (
                not actual
                and not record["approval"]
                and not record["dispatch"]
                and not names["ToolCallStarted"]
                and not names["PermissionDecided"]
                and len(s.requests) == 1
                and names["RunFailed"] == 1
            )
        else:
            count = {"allow": 1, "pair": 2}[kind]
            second = s.requests[1] if len(s.requests) == 2 else {}
            messages = second.get("input", second.get("messages", []))
            results = tool_results(api, messages)
            ok = (
                actual == [args] * count
                and record["approval"] == count * int(backend == "mcp")
                and record["dispatch"] == count
                and names["ToolCallStarted"] == count
                and len(s.calls) == count * int(backend == "mcp")
                and len(s.requests) == 2
                and record["completed"]
                and [i for i, _ in results] == ["c1", "c2"][:count]
                and all("readback-42" in enc(value) for _, value in results)
                and events[-1].get("RunCompleted", {}).get("output") == "done"
            )
            if label == "phase_leak":
                assistant = [m for m in messages if m.get("role") == "assistant"]
                ok = (
                    ok
                    and len(assistant) == 2
                    and assistant[0].get("phase") == "commentary"
                    and "phase" not in assistant[1]
                )
        record["verdict"] = "ok" if ok else "broken"
        if not ok:
            print(record, file=sys.stderr)
        return record, {
            "summary": record,
            "sse": s.first,
            "requests": s.requests,
            "mcp": s.calls,
            "journal": writes,
            "events": events,
        }


if __name__ == "__main__":
    out = Path(sys.argv[1]).resolve()
    with (
        HTTPServer(("127.0.0.1", 0), Handler) as server,
        (out / "results.csv").open("w") as results,
        (out / "trace.jsonl").open("w") as trace,
    ):
        threading.Thread(target=server.serve_forever, daemon=True).start()
        writer = None
        totals = Counter()
        for api in ["chat", "msg", "resp"]:
            for label, kind, stream in cases(api):
                for backend in ["local", "mcp"]:
                    row, data = run(server, api, backend, label, kind, stream)
                    if not writer:
                        writer = csv.DictWriter(results, fieldnames=row)
                        writer.writeheader()
                    writer.writerow(row)
                    print(enc(data), file=trace)
                    totals[api, kind, row["verdict"]] += 1
        server.shutdown()
        print(totals)
        if sum(totals.values()) != 420 or any(k[2] != "ok" for k in totals):
            sys.exit(1)
