import { createPublicClient, webSocket } from "viem";
import * as viem from "viem";
import { ethers, WebSocketProvider } from "ethers";

const wss = process.env.WSS_URL!;

export const client = createPublicClient({ transport: webSocket(wss) }); // flagged
export const named = viem.webSocket(wss, { reconnect: true }); // flagged
export const provider = new WebSocketProvider(wss); // flagged
export const qualified = new ethers.WebSocketProvider(wss); // flagged
export const older = new ethers.providers.WebSocketProvider(wss); // flagged
