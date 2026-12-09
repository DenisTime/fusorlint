import { HardhatUserConfig } from "hardhat/config";
import "@nomicfoundation/hardhat-toolbox";

declare const id: string;
declare const secret: string;

const forkUrl = process.env.MAINNET_RPC_URL;
// Values that are not literals are left alone.
const shared = { evmVersion: "cancun" };
const forking = { url: "https://eth.example/rpc" };
const evm = process.env.EVM_VERSION;

const config: HardhatUserConfig = {
  solidity: {
    version: "0.8.19",
    settings: { evmVersion: "paris" },
    compilers: [
      { version: "0.8.20", settings: shared },
      { version: "0.8.21", settings: { evmVersion: "London" } },
    ],
    overrides: {
      "contracts/A.sol": { version: "0.8.20", settings: { evmVersion: evm } },
    },
  },
  networks: {
    // A fork switched off, a fork held in a variable, and forking under a
    // network that is not the simulated one.
    hardhat: { forking: { url: forkUrl ?? "", enabled: false } },
    localhost: { url: "http://127.0.0.1:8545", forking: { url: "https://eth.example/rpc" } },
    other: { forking },
    // The key read from the environment, and look-alikes of a key.
    fusion: { url: process.env.FUSION_RPC_URL ?? "" },
    built: { url: `https://gateway.example/rpc/fk_${id}.${secret}` },
    column: { url: "fk_order_items.customer_id" },
    masked: { url: "fk_XXXXXXXX.XXXXXXXX" },
    short: { url: "https://gateway.example/rpc/fk_canary0000000000.AbCd" },
  },
  // A comment is not a literal: fk_canary0000000000.AbCdEfGh12345678
};

export default config;
