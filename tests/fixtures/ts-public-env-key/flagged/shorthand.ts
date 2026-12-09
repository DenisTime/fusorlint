import { createPublicClient } from "viem";
import { fusionHttp } from "fusorkit";

const apiKey = process.env.NEXT_PUBLIC_FUSION_API_KEY;
export const client = createPublicClient({ transport: fusionHttp({ apiKey }) });

export function describe(url: string, apiKey: string) {
  return `${url} ${apiKey.length}`;
}
