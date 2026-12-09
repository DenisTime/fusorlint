export default {
  networks: {
    hardhat: { forking: { url: process.env.MAINNET_RPC_URL ?? "" } },
  },
};
