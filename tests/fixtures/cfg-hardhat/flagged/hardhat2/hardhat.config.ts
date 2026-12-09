import { HardhatUserConfig } from "hardhat/config";
import "@nomicfoundation/hardhat-toolbox";

const config: HardhatUserConfig = {
  solidity: {
    compilers: [
      { version: "0.8.24", settings: { optimizer: { enabled: true }, evmVersion: "cancun" } },
      { version: "0.8.19" },
    ],
    overrides: {
      "contracts/Old.sol": { version: "0.8.20", settings: { evmVersion: "shanghai" } },
    },
  },
  networks: {
    hardhat: {
      forking: {
        url: process.env.MAINNET_RPC_URL ?? "",
        blockNumber: 19000000,
      },
    },
    fusion: {
      url: "https://gateway.example/rpc/fk_canary0000000000.AbCdEfGh12345678",
    },
    backup: {
      url: `https://gateway.example/rpc/fk_canary0000000000.AbCdEfGh12345678`,
    },
  },
};

export default config;
