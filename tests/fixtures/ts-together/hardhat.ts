import hre, { ethers } from "hardhat";

const remote = new ethers.JsonRpcProvider(process.env.FUSION_RPC_URL); // expect: ts/plain-http-transport
const browserKey = new ethers.JsonRpcProvider(process.env.VITE_RPC_KEY); // expect: ts/public-env-key
const socket = new ethers.WebSocketProvider("wss://gateway.example/ws"); // expect: ts/websocket
const pinned = "https://gateway.example/rpc/fk_canary0000000000.AbCdEfGh12345678"; // expect: ts/key-in-url

async function main() {
  const token = await ethers.getContractAt("Token", "0x5FbDB2315678afecb367f032d93F642f64180aa3");
  const latest = await ethers.provider.getBlock("latest"); // expect: ts/filtered-read
  token.on("Transfer", () => {}); // expect: ts/unlisted-action
  const past = await token.queryFilter(token.filters.Transfer()); // expect: ts/unlisted-action
  const logs = await ethers.provider.getLogs({}); // expect: ts/unlisted-action
  await ethers.provider.send("eth_getLogs", [{}]); // expect: ts/unlisted-method
  await remote.send("eth_sendTransaction", [{}]); // expect: ts/node-signing
  await remote.send("eth_newBlockFilter", []); // expect: ts/unlisted-method
  const signer = await remote.getSigner(); // expect: ts/node-signing
  const client = await hre.viem.getPublicClient();
  await client.getLogs({}); // expect: ts/unlisted-action
  await client.request({ method: "eth_getFilterLogs", params: ["0x1"] }); // expect: ts/unlisted-method
  await client.call({ to: "0x0", stateOverride: [] }); // expect: ts/override
  await client.estimateGas({ to: "0x0", stateOverride: [] }); // expect: ts/override
  await client.multicall({ contracts: [] }); // expect: ts/multicall
  console.log(latest, past, logs, signer, socket, browserKey, pinned);
}

main().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
