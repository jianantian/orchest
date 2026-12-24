// Compile against the same public entry point as an installed consumer.
import { startAsrStream, startTtsDuplex, streamSynthesize } from "orchest-sdk";
import type { AsrStreamOptions, TranscribeOptions, TtsOptions, TtsStreamEvent } from "orchest-sdk";

declare const asr: AsrStreamOptions;
const batch: TranscribeOptions = asr;
const ogg = { ...asr, format: "ogg" as const };
startAsrStream(ogg, () => {});
// @ts-expect-error Ogg is only supported by the streaming API.
const invalid: TranscribeOptions = ogg;

function legacy(event: TtsStreamEvent) {
  const kind: "audio" | "flush_accepted" | "flushed" | "cancelled" |
    "context_ended" | "done" | "session_closed" | "error" = event.kind;
  return kind;
}

async function check(options: TtsOptions) {
  for await (const event of await streamSynthesize("hello", options)) legacy(event);
  for await (const event of await startTtsDuplex(options)) legacy(event);
  const plain = await startTtsDuplex({ ...options, options: { require_capabilities: ["flush"] } });
  for await (const event of plain) legacy(event);
  const aligned = await startTtsDuplex({
    ...options, options: { require_capabilities: ["flush", "words"] },
  });
  for await (const event of aligned) {
    if (event.kind === "words") {
      const start: number = event.words[0].start_ms;
      const anchor: number = event.audio_start_sequence;
      // @ts-expect-error Word events do not contain an audio buffer.
      event.audio;
    } else legacy(event);
  }
}
