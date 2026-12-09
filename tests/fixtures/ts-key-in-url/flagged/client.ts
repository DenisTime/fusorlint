import { createPublicClient, http } from "viem";

const key = "fk_canary0000000000.AbCdEfGh12345678";
const url = 'https://gateway.example/rpc/fk_canary0000000000.AbCdEfGh12345678';
export const client = createPublicClient({
  transport: http(`https://gateway.example/rpc/fk_canary0000000000.AbCdEfGh12345678`),
});
// Përshëndetje 🚀: a key after an interpolation.
export const tagged = String.raw`${url}?k=fk_canary0000000000.AbCdEfGh12345678`;
export { key };
