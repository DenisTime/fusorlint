import { HardhatUserConfig } from "hardhat/config";

const config: HardhatUserConfig = {
  solidity: "0.8.24",
  networks: {
    hardhat: { forking: { url: "https://eth.example/rpc" }
  },
;

export default config;
