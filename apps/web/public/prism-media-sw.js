self.addEventListener("install", event => event.waitUntil(self.skipWaiting()));
self.addEventListener("activate", event => event.waitUntil(self.clients.claim()));

function gone() {
  return new Response(null, { status: 410, headers: { "Cache-Control": "no-store" } });
}

async function serve({ clientId, request }, path) {
  const client = clientId && await self.clients.get(clientId);
  if (!client || request.signal.aborted) return gone();
  const { port1: port, port2 } = new MessageChannel();
  let pending;
  let closed = false;
  const close = () => {
    if (closed) return;
    closed = true;
    request.signal.removeEventListener("abort", close);
    port.postMessage("cancel");
    port.close();
    pending?.(null);
  };
  request.signal.addEventListener("abort", close, { once: true });
  const receive = timeout => new Promise(resolve => {
    if (closed) return resolve(null);
    const timer = setTimeout(close, timeout);
    pending = data => {
      clearTimeout(timer);
      pending = undefined;
      resolve(data);
    };
    port.onmessage = event => pending?.(event.data);
  });
  client.postMessage({ type: "prism-media", path, range: request.headers.get("Range") }, [port2]);
  const info = await receive(5000);
  if (!info) {
    close();
    return gone();
  }
  let remaining = info.end - info.start;
  if (request.method === "HEAD" || !remaining) {
    close();
    return new Response(null, info);
  }
  const body = new ReadableStream({
    async pull(controller) {
      port.postMessage("read");
      const bytes = await receive(60000);
      if (!(bytes instanceof Uint8Array) || !bytes.length || bytes.length > remaining) {
        close();
        controller.error(new Error("Unable to read media range."));
        return;
      }
      controller.enqueue(bytes);
      remaining -= bytes.length;
      if (!remaining) {
        controller.close();
        close();
      }
    },
    cancel: close,
  });
  return new Response(body, info);
}

const mediaPath = new URL(self.registration.scope).pathname === "/cast-receiver/"
  ? "/cast-receiver/media/" : "/prism-media/";

self.addEventListener("fetch", event => {
  const { request } = event;
  const url = new URL(request.url);
  if (url.origin !== self.location.origin || !url.pathname.startsWith(mediaPath)) return;
  const allowed = ["GET", "HEAD"].includes(request.method) && ["", "video", "audio"].includes(request.destination);
  event.respondWith(allowed && !url.search ? serve(event, url.pathname) : gone());
});
