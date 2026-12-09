import { getBlockNumber } from "viem/actions";

export async function latest(client: any) {
  return getBlockNumber(client);
}
