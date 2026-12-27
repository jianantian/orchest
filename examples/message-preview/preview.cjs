"use strict";

// One instance per primary stream. Do not unwrap child_run_event.
class Preview {
  id = null;
  ended = false;

  clear() {
    if (this.id === null) return null;
    this.id = null;
    return { type: "discard" };
  }

  observe(event) {
    if (event.run_depth !== 0 || event.child_run_id !== null) return null;
    switch (event.type) {
      case "message_started":
        this.id = event.message_id;
        this.ended = false;
        return { type: "start", message_id: this.id };
      case "run_failed":
      case "run_aborted":
      case "run_completed":
      case "run_restarted":
      case "model_retry":
      case "request_opened":
      case "tool_call_started":
        return this.clear();
      case "model_stream_chunk":
        return event.delta.ToolUseStart ? this.clear() : null;
    }
    if (this.ended || this.id === null || event.message_id !== this.id) return null;
    if (event.type === "message_updated") {
      if (event.delta.type === "text") return { type: "append", text: event.delta.text };
      if (event.delta.type === "tool_use_args") return this.clear();
    }
    if (event.type === "message_ended") {
      if (event.stop_reason !== "EndTurn") return this.clear();
      this.ended = true;
      return { type: "end" };
    }
    return null;
  }
}

module.exports = { Preview };
