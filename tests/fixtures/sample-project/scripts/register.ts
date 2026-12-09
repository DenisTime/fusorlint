import { createWalletClient, http, parseAbi, type Address, type Hex } from "viem";
import { privateKeyToAccount } from "viem/accounts";
import { client } from "./client";

const registryAbi = parseAbi([
  "function register(bytes32 name)",
  "function ownerOf(bytes32 name) view returns (address)",
]);

// The rollup that the shared client reads from; both wallet clients send there.
const rollup = process.env.ROLLUP_URL;

// Signs in this process, with the registrant's own key.
export const registrant = createWalletClient({
  account: privateKeyToAccount(process.env.REGISTRANT_PRIVATE_KEY as Hex),
  transport: http(rollup),
});

// Leaves the signing to the node, which would have to hold the operator's key.
export const operator = createWalletClient({
  account: "0x6f2c9a1e4b8d3c7a5e0f9b2d4c6a8e1f3b5d7c90",
  transport: http(rollup),
});

export async function register(registry: Address, name: Hex) {
  // Checks the call against a balance that the operator does not have.
  await client.simulateContract({
    account: operator.account,
    address: registry,
    abi: registryAbi,
    functionName: "register",
    args: [name],
    stateOverride: [{ address: operator.account.address, balance: 10n ** 18n }],
  });
  // The same read, without an override.
  const owner = await client.readContract({
    address: registry,
    abi: registryAbi,
    functionName: "ownerOf",
    args: [name],
  });
  const hash = await registrant.writeContract({
    address: registry,
    abi: registryAbi,
    functionName: "register",
    args: [name],
    chain: null,
  });
  return { owner, receipt: await client.waitForTransactionReceipt({ hash }) };
}
