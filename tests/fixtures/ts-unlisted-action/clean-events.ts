// on and once on receivers that are not shown to be a provider or contract.
import { ethers } from "ethers";
import { io } from "socket.io-client";
import { EventEmitter } from "node:events";
import { createServer } from "node:http";
import { contract } from "./legal";

const socket = io(process.env.SOCKET_URL);
const server = createServer();
const bus = makeBus();

export function f(emitter: EventEmitter, handle, name: string) {
  socket.on("Transfer", () => {});
  emitter.once("Deposit", () => {});
  server.on("Request", () => {});
  contract.on("Signed", () => {});
  bus.on("Transfer", () => {});
  handle.once("Deposit", () => {});
  return ethers.parseEther(name);
}

function makeBus() {
  return new EventEmitter();
}
