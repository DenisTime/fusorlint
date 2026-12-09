// Raw-looking requests to things the file shows are not a client.
import { createPublicClient, http } from "viem";
import axios from "axios";
import { request } from "./http";
import type { Response } from "express";

export const client = createPublicClient({ transport: http(process.env.RPC_URL) });
const api = axios.create();

export async function handle(res: Response) {
  res.send("eth_getLogs");
  await axios.request({ method: "eth_getLogs" });
  await api.request({ method: "eth_getLogs" });
  await request({ method: "eth_getLogs" });
}
