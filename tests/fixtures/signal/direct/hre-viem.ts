export default async function deploy(hre: any) {
  const client = await hre.viem.getPublicClient();
  return client.getBlockNumber();
}
