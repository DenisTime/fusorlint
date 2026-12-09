import { JsonRpcProvider } from "ethers";

// `process` here is a parameter, not Node's.
export function local(process: { env: Record<string, string> }) {
  return new JsonRpcProvider(process.env.FUSION_RPC_URL);
}
