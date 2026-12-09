import { createPublicClient, http } from "viem";
import { getProof, getStorageAt } from "viem/actions";

const client = createPublicClient({ transport: http(process.env.RPC_URL) });
export const proof = await getProof(client, { address: "0x0", storageKeys: [] }); // flagged
export const slot = await getStorageAt(client, { address: "0x0", slot: "0x0" });
