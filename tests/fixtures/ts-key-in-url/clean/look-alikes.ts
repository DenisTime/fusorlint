import { createPublicClient, http } from "viem";

declare const id: string;
declare const secret: string;
declare const sep: string;

// The prefix alone, and the documented form with angle brackets.
export const prefix = "fk_";
export const form = "fk_<keyId>.<secret>";
// An ID or a secret shorter than eight characters.
export const shortId = "fk_canary0.AbCdEfGh12345678";
export const shortSecret = "fk_canary0000000000.AbCd";
// The key's shape without a digit in the secret: a column name, placeholders.
export const column = "fk_order_items.customer_id";
export const placeholder = "fk_your-key-id.your-secret-here";
export const masked = "fk_XXXXXXXX.XXXXXXXX";
// fk_ inside a longer word.
export const inWord = "myfk_canary0000000000.AbCdEfGh12345678";
// An interpolation between fk_ and the rest, or between the ID and the secret.
export const built = `fk_${id}.${secret}`;
export const split = `fk_canary0000000000${sep}AbCdEfGh12345678`;
// Built at run time from parts that are not keys.
export const joined = "https://gateway.example/rpc/" + process.env.FUSION_KEY;
// A comment is not a literal: fk_canary0000000000.AbCdEfGh12345678
export const client = createPublicClient({ transport: http("https://gateway.example/rpc") });
