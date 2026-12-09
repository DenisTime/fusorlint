require("@nomicfoundation/hardhat-toolbox");

module.exports = {
  solidity: {
    version: "0.8.24",
    settings: { evmVersion: "Cancun" },
  },
  networks: {
    hardhat: {
      forking: { url: "https://eth.example/rpc", enabled: true },
    },
  },
};
