import { BrowserProvider, Contract } from "ethers";

export async function connect(abi: string[], address: string) {
  const provider = new BrowserProvider(window.ethereum);
  await provider.send("eth_requestAccounts", []);
  const accounts = await provider.send("eth_accounts", []);
  const signer = await provider.getSigner();
  await provider.send("personal_sign", ["0x68656c6c6f", accounts[0]]);
  await signer.signMessage("hello");
  return new Contract(address, abi, signer);
}
