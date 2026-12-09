import { createPublicClient } from "viem";
import { fusionHttp } from "fusorkit";

const apiKey = process.env.NEXT_PUBLIC_FUSION_API_KEY;
// The parameter hides the const: the key comes from the caller.
export function clientFor(apiKey: string) {
  return createPublicClient({ transport: fusionHttp({ apiKey }) });
}
export const configured = apiKey;
