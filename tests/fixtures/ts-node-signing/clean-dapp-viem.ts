import { createPublicClient, createWalletClient, custom, http, parseEther } from "viem";
import { mainnet } from "viem/chains";

export const publicClient = createPublicClient({ chain: mainnet, transport: http() });
export const walletClient = createWalletClient({
  chain: mainnet,
  transport: custom(window.ethereum!),
});

export async function pay(to: `0x${string}`) {
  const [address] = await walletClient.requestAddresses();
  await walletClient.request({
    method: "wallet_addEthereumChain",
    params: [{ chainId: "0x1", chainName: "Main", rpcUrls: [] }],
  });
  await walletClient.request({ method: "eth_signTypedData_v4", params: [address, "{}"] });
  const hash = await walletClient.sendTransaction({ account: address, to, value: parseEther("1") });
  return publicClient.waitForTransactionReceipt({ hash });
}
