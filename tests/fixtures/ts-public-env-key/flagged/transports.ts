import { createPublicClient, http, webSocket } from "viem";
import { WebSocketProvider } from "ethers";

const url = "https://gateway.example/rpc";
export const a = createPublicClient({
  transport: http(url, { fetchOptions: { headers: { "X-API-Key": process.env.VITE_FUSION_API_KEY! } } }),
});
export const b = createPublicClient({ transport: webSocket(process.env.NEXT_PUBLIC_WS_KEYS) });
export const c = new WebSocketProvider([process.env.PUBLIC_APIKEY][0]);
