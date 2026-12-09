import { ethers, JsonRpcProvider } from "ethers";

export const p = new JsonRpcProvider(process.env.RPC_URL);
export const q = new ethers.JsonRpcProvider(Deno.env.get("FUSION_ENDPOINT"));
