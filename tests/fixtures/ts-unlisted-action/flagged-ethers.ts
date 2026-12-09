import { Contract, JsonRpcProvider, type Signer } from "ethers";

const provider = new JsonRpcProvider(process.env.RPC_URL);

export async function read(address: string, abi: string[]) {
  const contract = new Contract(address, abi, provider);
  const logs = await provider.getLogs({ address });
  const events = await contract.queryFilter("Transfer");
  contract.on("Transfer", (from: string, to: string) => console.log(from, to));
  contract.once(contract.filters.Approval(), () => {});
  provider.on({ address, topics: [] }, () => {});
  provider.on("pending", () => {});
  return [logs, events];
}

export async function more(token: Contract, signer: Signer, bus: unknown) {
  token.on("Transfer", () => {});
  const deployed = await hre.ethers.getContractAt("Token", "0x0");
  deployed.once("Approval", () => {});
  const signed = token.connect(signer);
  signed.on("Transfer", () => {});
  const filter = token.filters.Transfer();
  bus.on(filter, () => {});
  token.connect(signer).on("Approval", () => {});
}
