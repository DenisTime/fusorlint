import { configVariable, defineConfig } from "hardhat/config";

const simulated = process.env.SIMULATED ?? "edr-simulated";

export default defineConfig({
  solidity: {
    profiles: {
      default: { version: "0.8.28", settings: { evmVersion: "paris" } },
    },
  },
  networks: {
    hardhatMainnet: { type: "edr-simulated", chainType: "l1" },
    // The type is not a literal, so the fork is not certain.
    maybe: { type: simulated, forking: { url: configVariable("MAINNET_RPC_URL") } },
    sepolia: { type: "http", url: configVariable("SEPOLIA_RPC_URL") },
  },
});
