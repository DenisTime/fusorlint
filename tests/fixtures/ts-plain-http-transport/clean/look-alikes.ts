import { createPublicClient, http as viemHttp } from "viem";
import { JsonRpcProvider, WebSocketProvider } from "ethers";

// No argument: viem takes the chain's default URL.
export const a = createPublicClient({ transport: viemHttp() });
// Names that neither hold FUSION nor end with RPC_URL.
export const b = createPublicClient({ transport: viemHttp(process.env.MAINNET_URL) });
export const c = new JsonRpcProvider(process.env.RPC_URL_BACKUP);
// Not an HTTP transport, and a function of this file named http.
const http = (u?: string) => u;
export const d = http(process.env.FUSION_RPC_URL);
export const e = fetch(process.env.FUSION_RPC_URL!);
export const w = new WebSocketProvider(process.env.FUSION_RPC_URL!);
// A variable that is not a const, and two steps of const.
let changing = process.env.FUSION_RPC_URL;
changing = "https://gateway.example/rpc";
export const g = createPublicClient({ transport: viemHttp(changing) });
const first = process.env.FUSION_RPC_URL;
const second = first;
export const h = createPublicClient({ transport: viemHttp(second) });
// A literal URL.
export const i = new JsonRpcProvider("https://gateway.example/rpc");
