"""Drive the installed wheel without restarting when the deployment changes."""
import asyncio
import json
import os
from importlib.metadata import version

import orchest
from orchest import Agent, generate, stream_synthesize, transcribe


def record(phase, operation, **values):
    print(json.dumps(dict(phase=phase, operation=operation, **values)), flush=True)


async def main():
    print(json.dumps({"identity": dict(pid=os.getpid(), path=orchest.__file__,
          native=orchest.orchest_py.__file__, version=version("orchest-py"))}), flush=True)
    try:
        await orchest.start_asr_stream(
            provider="volcengine", model="Private/A/vNext:7", format="pcm", sample_rate=16000,
            api_key="fixture-key", api_url=os.environ["FIXED"], on_event=lambda event: None,
        )
    except orchest.ModelError as error:
        if error.code != "invalid_request":
            raise
    else:
        raise RuntimeError("fixed ASR accepted a different model")
    print(json.dumps({"fixed_asr": "invalid_request"}), flush=True)
    retained = None
    for phase in ("A", "B", "rollback"):
        slot = "B" if phase == "B" else "A"
        model = f"Private/{slot}/vNext:7"
        base = os.environ["HTTP"] + "/" + slot
        agent = Agent(name="routing", model="openai/chat/" + model, system_prompt="Echo",
                      api_key="fixture-key", api_url=base, max_tokens=32)
        events = agent.run_sync(phase)
        text = "".join(e["delta"]["Text"]["delta"] for e in events
                       if e["type"] == "model_stream_chunk" and "Text" in e["delta"])
        usage, = [e["tokens"] for e in events if e["type"] == "model_call_completed"]
        if events[-1]["type"] != "run_completed" or events[-1]["output"] != text:
            raise RuntimeError("chat output disagrees with streamed text")
        record(phase, "chat", text=text, usage=usage)
        transcript = transcribe(b"pcm", "mp3", provider="aliyun", model=model,
                                api_key="fixture-key", api_url=base + "/asr")
        record(phase, "asr", text=transcript)
        segments = []
        session = await orchest.start_asr_stream(
            provider="aliyun", model=model, format="pcm", sample_rate=16000,
            api_key="fixture-key", api_url=os.environ["WSS"] + "/asr/" + slot,
            options={"ca_cert_pem": os.environ["CA"]}, on_event=segments.append,
        )
        await session.send_audio(bytes(320))
        session.finish()
        await session.wait()
        record(phase, "streaming", text="".join(e["text"] for e in segments if e["kind"] == "stable"))
        options = dict(model=model, prompt=phase, api_key="fixture-key", api_url=base, timeout_ms=20000)
        for kind, provider in [("image", "volcengine"), ("music", "minimax")]:
            extra = {"music": {"instrumental": True}} if kind == "music" else {}
            result = await generate(provider=provider, output=kind, **options, **extra)
            record(phase, kind, assets=result["assets"])
        video = asyncio.create_task(generate(provider="volcengine", output="video", **options))
        stream = await stream_synthesize(
            phase, provider="volcengine", voice="speaker-" + slot, format="mp3",
            api_key="fixture-key", api_url=os.environ["WSS"] + "/" + slot,
            provider_options={"ca_cert_pem": os.environ["CA"], "resource_id": "resource-" + slot},
        )
        iterator = aiter(stream)
        event = await anext(iterator)
        if event["kind"] != "audio" or event["audio"] != ("ID3" + phase).encode():
            raise RuntimeError("wrong speech data")
        current = phase, stream, iterator, video
        if phase == "A":
            retained = current
            continue
        for label, speech, events, job in ([current, retained] if phase == "B" else [current]):
            if [event["kind"] async for event in events] != ["done"]:
                raise RuntimeError("missing speech completion")
            record(label, "tts", usage=await speech.usage())
            record(label, "video", assets=(await job)["assets"])


asyncio.run(main())
