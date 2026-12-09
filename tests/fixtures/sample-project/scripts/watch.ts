import { formatEther, type Address } from "viem";
import { client } from "./client";

// Prints the balance of an account at every new block. Not finished.
export function watchBalance(account: Address) {
  return client.watchBlockNumber({
    onBlockNumber: async () => {
      const balance = await client.getBalance({ address: account });
      console.log(formatEther(balance));
    },
