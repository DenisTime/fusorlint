// Receivers the file shows not to be a viem client, none of whose classes
// or objects is declared here with a getLogs of its own.
import { parseEther } from "viem";
import pino from "pino";
import { logger } from "./logger";
import * as store from "./store";
import type { Archive } from "./archive";
import { Base } from "./base";
import { Alchemy } from "alchemy-sdk";

class Wrapper extends Base {}

interface Reader {
  size: number;
}

const log = pino();
const alchemy = new Alchemy();
const history = require("./history");

export class Service {
  svc = new Wrapper();

  run() {
    this.svc.getLogs(1);
    return parseEther("1");
  }
}

export function f(wrapped: Wrapper, reader: Reader, archive: Archive) {
  logger.getLogs();
  log.getLogs();
  store.getLogs();
  history.getLogs();
  wrapped.getLogs();
  reader.getLogs();
  archive.getLogs();
  pino().getLogs();
  alchemy.core.getLogs();
}
