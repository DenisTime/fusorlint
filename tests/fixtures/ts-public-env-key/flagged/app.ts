import { createPublicClient, http } from "viem";
import { JsonRpcProvider } from "ethers";
import { fusionHttp } from "fusorkit";

export const a = createPublicClient({
  transport: fusionHttp({ apiKey: process.env.NEXT_PUBLIC_FUSION_API_KEY! }),
});
const key = import.meta.env.VITE_API_KEY;
export const b = createPublicClient({ transport: http(`https://gateway.example/rpc/${key}`) });
export const c = createPublicClient({ transport: fusionHttp({ apiKey: key }) });
export const p = new JsonRpcProvider(process.env.REACT_APP_FUSION_KEY_URL, 1);
export const q = createPublicClient({ transport: fusionHttp({ url: process.env.PUBLIC_RPC_KEY }) });
