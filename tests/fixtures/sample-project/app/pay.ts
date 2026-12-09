import { createWalletClient, custom, parseEther, type Address } from "viem";

// The web app pays from the visitor's own wallet, which signs in the browser.
export async function pay(to: Address) {
  const wallet = createWalletClient({
    account: "0x3a9c7e5b1d2f4a6c8e0b9d7f5a3c1e2b4d6f8a0c",
    transport: custom(window.ethereum!),
  });
  return wallet.sendTransaction({ to, value: parseEther("0.01"), chain: null });
}
