import { createPublicClient, createWalletClient, custom, http } from "viem";
import type { PublicClient } from "viem";
import { mnemonicToAccount, privateKeyToAccount } from "viem/accounts";
import { BrowserProvider, JsonRpcProvider } from "ethers";

const url = process.env.RPC_URL!;

// A wallet in the browser signs: the client is built from the injected provider.
const injected = createWalletClient({ transport: custom(window.ethereum!) });
await injected.request({ method: "eth_requestAccounts" });
await injected.request({ method: "eth_sendTransaction", params: [tx] });
await injected.request({ method: "personal_sign", params: [data, from] });
await injected.request({ method: "wallet_switchEthereumChain", params: [{ chainId: "0x1" }] });
const browser = new BrowserProvider(window.ethereum);
await browser.send("eth_requestAccounts", []);
const browserSigner = await browser.getSigner();

// An address as the account of a client over the injected wallet: the wallet signs.
const dapp = createWalletClient({
  account: "0x5FbDB2315678afecb367f032d93F642f64180aa3",
  transport: custom(window.ethereum!),
});

// Clients received from elsewhere: their origin is not known.
export async function received(client: PublicClient, given: JsonRpcProvider) {
  await client.request({ method: "eth_sendTransaction", params: [tx] });
  await given.getSigner();
  await given.send("eth_accounts", []);
}
await window.ethereum.request({ method: "eth_accounts" });

// Local accounts sign in the code.
const local = createWalletClient({ account: privateKeyToAccount(key), transport: http(url) });
const phrase = createWalletClient({ account: mnemonicToAccount(words), transport: http(url) });
const named = createWalletClient({ account, transport: http(url) });
const member = createWalletClient({ account: config.account, transport: http(url) });

// An address that a later spread may replace.
const spread = createWalletClient({
  account: "0x5FbDB2315678afecb367f032d93F642f64180aa3",
  transport: http(url),
  ...overrides,
});

// Served methods, and a method held in a variable.
const pub = createPublicClient({ transport: http(url) });
await pub.request({ method: "eth_sendRawTransaction", params: [signed] });
await pub.request({ method: "eth_chainId" });
await pub.request({ method: methodName });
const node = new JsonRpcProvider(url);
await node.send("eth_blockNumber", []);
await node.getBlockNumber();

// A method built from a template with an expression: the tool cannot read it.
await pub.request({ method: `eth_${kind}` });
await node.send(`eth_${kind}`, []);

// A node on this machine, its URL written out: it holds the accounts of a test node.
const localNode = new JsonRpcProvider("http://127.0.0.1:8545");
await localNode.getSigner(0);
await localNode.send("eth_accounts", []);
const localWallet = createWalletClient({
  account: "0x5FbDB2315678afecb367f032d93F642f64180aa3",
  transport: http("http://localhost:8545"),
});
await localWallet.request({ method: "eth_sendTransaction", params: [tx] });
