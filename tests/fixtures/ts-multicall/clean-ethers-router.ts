import { Contract, JsonRpcProvider, Wallet } from "ethers";

// An ethers project calling the multicall function of a swap router contract.
const provider = new JsonRpcProvider(process.env.RPC_URL);
const wallet = new Wallet(process.env.PRIVATE_KEY!, provider);
const router = new Contract("0x0", ["function multicall(bytes[] data) returns (bytes[])"], wallet);
await router.multicall(["0x"]);
