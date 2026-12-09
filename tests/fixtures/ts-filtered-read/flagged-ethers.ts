import { JsonRpcProvider } from "ethers";

const provider = new JsonRpcProvider(process.env.RPC_URL);
const network = await provider.getNetwork();
const code = await provider.getCode("0x0"); // flagged
const slot = await provider.getStorageAt("0x0", 0);
export { network, code, slot };
