import { createPublicClient, http } from "viem";
import { webSocket as feed } from "./feed";

// An HTTP transport.
export const client = createPublicClient({ transport: http(process.env.RPC_URL) });

// The browser's own WebSocket, for a chat or a price feed.
const socket = new WebSocket("wss://example.org/prices");
socket.onmessage = (e) => console.log(e.data);

// A function of this file, and one of another file, both called webSocket.
function webSocket(url: string) {
  return new WebSocket(url);
}
webSocket("wss://example.org/chat");
feed("wss://example.org/feed");

// A provider class of this file with a similar name.
class WebSocketProvider {
  constructor(readonly url: string) {}
}
new WebSocketProvider("wss://example.org");
