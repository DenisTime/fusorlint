import { JsonRpcProvider } from "ethers";

const provider = new JsonRpcProvider(process.env.RPC_URL);
export const network = await provider.getNetwork();
export const slot = await provider.getStorage("0x0", 0); // flagged
