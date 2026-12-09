import { createPublicClient, http } from "viem";

const url = process.env.FUSION_RPC_URL;
// The parameter hides the const: the URL comes from the caller.
export function clientFor(url: string) {
  return createPublicClient({ transport: http(url) });
}
export const configured = url;
