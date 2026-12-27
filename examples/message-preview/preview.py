"""Optional primary-stream consumer. Keep approvals and delivery in the host."""


class Preview:
    def __init__(self):
        self.message_id = None
        self.ended = False

    def clear(self):
        if self.message_id is not None:
            self.message_id = None
            return {"type": "discard"}

    def observe(self, event):
        if event["run_depth"] != 0 or event["child_run_id"] is not None:
            return None
        kind = event["type"]
        if kind == "message_started":
            self.message_id = event["message_id"]
            self.ended = False
            return {"type": "start", "message_id": self.message_id}
        if kind in ("run_failed", "run_aborted", "run_completed", "run_restarted",
                    "model_retry", "request_opened", "tool_call_started"):
            return self.clear()
        if kind == "model_stream_chunk" and isinstance(event["delta"], dict):
            if "ToolUseStart" in event["delta"]:
                return self.clear()
        if self.ended or self.message_id is None or event.get("message_id") != self.message_id:
            return None
        if kind == "message_updated":
            delta = event["delta"]
            if delta["type"] == "text":
                return {"type": "append", "text": delta["text"]}
            if delta["type"] == "tool_use_args":
                return self.clear()
        if kind == "message_ended":
            if event["stop_reason"] != "EndTurn":
                return self.clear()
            self.ended = True
            return {"type": "end"}
        return None
