import { HardhatUserConfig } from "hardhat/config";

const config: HardhatUserConfig = {
  networks: {
    fusion: { url: "https://gateway.example/rpc/fk_canary0000000000.AbCdEfGh12345678" }
  },
;

export default config;
