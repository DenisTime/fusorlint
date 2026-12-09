import { createPublicClient, http } from "viem";
import { AlchemyProvider, JsonRpcProvider } from "ethers";
import { fusionHttp } from "fusorkit";

declare function loadMap(key: string | undefined): void;

// A public variable that holds no key.
export const chainId = Number(process.env.NEXT_PUBLIC_CHAIN_ID);
export const a = createPublicClient({ transport: http(process.env.NEXT_PUBLIC_RPC_URL) });
// Public keys that reach no transport.
console.log(process.env.NEXT_PUBLIC_MAPS_KEY);
const mapsKey = import.meta.env.VITE_MAPS_KEY;
loadMap(mapsKey);
// A key in a variable without a public prefix, read on a server.
export const b = createPublicClient({
  transport: fusionHttp({ apiKey: process.env.FUSION_API_KEY! }),
});
// KEY inside a longer word of the name, not a word of its own.
export const c = createPublicClient({ transport: http(process.env.NEXT_PUBLIC_MONKEY_RPC_URL) });
export const k = createPublicClient({ transport: http(process.env.NEXT_PUBLIC_KEYCLOAK_URL) });
// A provider of another service, which cannot take this gateway's URL.
export const alchemy = new AlchemyProvider("mainnet", process.env.NEXT_PUBLIC_ALCHEMY_KEY);
// A constant that shares the name of a public variable but is not read from the environment.
const NEXT_PUBLIC_FUSION_API_KEY = "not-a-secret";
export const d = createPublicClient({
  transport: fusionHttp({ apiKey: NEXT_PUBLIC_FUSION_API_KEY }),
});
// Two steps of const: beyond what the rule follows.
const first = process.env.NEXT_PUBLIC_FUSION_API_KEY;
const second = first;
export const p = new JsonRpcProvider(second);
