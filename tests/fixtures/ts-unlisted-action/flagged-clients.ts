import { usePublicClient } from "wagmi";
import { getPublicClient } from "@wagmi/core";
import { createPublicClient, http, type PublicClient } from "viem";
import { viem } from "hardhat";
import { ethers } from "ethers";

type HardhatClient = Awaited<ReturnType<typeof viem.getPublicClient>>;

const router = { getLogs: async () => [] };
interface LogSource {
  getLogs(): Promise<unknown[]>;
}

export function useLogs() {
  const client = usePublicClient();
  return client.getLogs();
}

export async function events(config: unknown) {
  const core = getPublicClient(config);
  return core.getContractEvents({});
}

export class Reader {
  private provider: ethers.JsonRpcProvider;
  constructor(private client: PublicClient) {
    this.provider = new ethers.JsonRpcProvider("");
  }
  read() {
    this.client.getLogs();
    return this.provider.getLogs({});
  }
}

const real = createPublicClient({ transport: http() });
export const logs = real.getLogs();

export function local(hc: HardhatClient, source: LogSource) {
  hc.getLogs();
  return [router, source];
}
