import { createPublicClient } from "viem";
import { fusionHttp } from "./my-transport";

// fusionHttp from another module is not fusorkit's, and `http` here is not viem's.
const http = (u?: string) => fusionHttp({ apiKey: u });
export const a = createPublicClient({ transport: http(process.env.NEXT_PUBLIC_FUSION_API_KEY) });
export const b = fusionHttp({ apiKey: process.env.VITE_API_KEY });
