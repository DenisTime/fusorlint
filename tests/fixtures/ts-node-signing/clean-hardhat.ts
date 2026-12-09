import hre, { ethers } from "hardhat";

async function main() {
  const [deployer, other] = await ethers.getSigners();
  const signer = await ethers.getSigner(other.address);
  const provider = ethers.provider;
  await provider.send("eth_accounts", []);
  await provider.send("eth_sendTransaction", [{ from: deployer.address, to: other.address }]);
  await provider.getSigner();
  const wallet = await hre.viem.getWalletClient("0x5FbDB2315678afecb367f032d93F642f64180aa3");
  const pc = await hre.viem.getPublicClient();
  await pc.request({ method: "eth_accounts" });
  await hre.ethers.provider.getSigner(0);
  console.log(await signer.getAddress(), wallet.account.address);
}

main().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
