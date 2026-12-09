import { createPublicClient, http } from "viem";

const url = process.env.FUSION_RPC_URL;
export const client = createPublicClient({ transport: http(url) });
export const hosts = ["a", "b"].map((url) => url.length);
export function later() {
  return createPublicClient({ transport: http(LATER_URL) });
}
const LATER_URL = process.env.BACKUP_RPC_URL;
