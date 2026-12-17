// Canary Gate plugin for OpenCode V2.
//
// Copy this file to <project>/.opencode/plugins/canary-gate.ts (or a directory
// configured in opencode.jsonc under "plugins"), then run the Canary Gate
// OpenCode adapter in relay mode:
//
//   CANARY_URL=http://127.0.0.1:8787 CANARY_REVIEWER=alice \
//     node adapters/opencode/adapter.mjs --listen 8788
//
// Every permission.asked / permission.replied event is forwarded to the adapter,
// which buffers the request and posts one Canary Gate event v1 when the human
// decides. Nothing is posted for allow/deny rules (they emit no permission.asked).
import { Plugin } from "@opencode/plugin"

const ADAPTER_URL = (process.env.CANARY_ADAPTER_URL || "http://127.0.0.1:8788").replace(/\/+$/, "")

export default Plugin.define({
  id: "canary-gate",
  setup(ctx) {
    const controller = new AbortController()

    void (async () => {
      try {
        for await (const event of ctx.event.subscribe({
          types: ["permission.asked", "permission.replied"],
          signal: controller.signal,
        })) {
          try {
            await fetch(`${ADAPTER_URL}/event`, {
              method: "POST",
              headers: { "content-type": "application/json" },
              body: JSON.stringify(event),
            })
          } catch (err) {
            console.error(`[canary-gate] failed to forward ${event.type}: ${err}`)
          }
        }
      } catch (err) {
        if (!controller.signal.aborted) {
          console.error(`[canary-gate] event subscription ended: ${err}`)
        }
      }
    })()

    return () => controller.abort()
  },
})
