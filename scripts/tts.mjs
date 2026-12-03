// MiMo-V2.5-TTS voice-over for the promo. Reads promo/vo.json, writes vo1..voN.wav.
// usage: MIMO_API_KEY=xxx node scripts/tts.mjs <outDir>
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { join, resolve } from "node:path";

const outDir = resolve(process.argv[2] || ".");
const cfg = JSON.parse(readFileSync(join(import.meta.dirname, "..", "promo", "vo.json"), "utf8"));
const key = process.env.MIMO_API_KEY;

if (!key) {
  console.error("MIMO_API_KEY is not set");
  process.exit(2);
}
mkdirSync(outDir, { recursive: true });

for (const [i, line] of cfg.lines.entries()) {
  const n = i + 1;
  let lastErr = "";
  for (let attempt = 1; attempt <= 2; attempt++) {
    try {
      const res = await fetch("https://api.xiaomimimo.com/v1/chat/completions", {
        method: "POST",
        headers: { "api-key": key, "Content-Type": "application/json" },
        body: JSON.stringify({
          model: "mimo-v2.5-tts",
          messages: [
            { role: "user", content: cfg.style },
            { role: "assistant", content: line.text },
          ],
          audio: { format: "wav", voice: cfg.voice },
        }),
      });
      if (!res.ok) throw new Error(`HTTP ${res.status} ${(await res.text()).slice(0, 300)}`);
      const body = await res.json();
      const b64 = body?.choices?.[0]?.message?.audio?.data;
      if (!b64) throw new Error("no audio in response: " + JSON.stringify(body).slice(0, 300));
      writeFileSync(join(outDir, `vo${n}.wav`), Buffer.from(b64, "base64"));
      console.log(`vo${n}: ${line.text.slice(0, 14)}…`);
      lastErr = "";
      break;
    } catch (e) {
      lastErr = e.message;
    }
  }
  if (lastErr) {
    console.error(`vo${n} failed: ${lastErr}`);
    process.exit(1);
  }
}
