import { StaticJsonRpcProvider } from "@ethersproject/providers";

export const provider = new StaticJsonRpcProvider(process.env.RPC_URL);
