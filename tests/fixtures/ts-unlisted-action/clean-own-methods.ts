// The project's own getLogs, in a file that uses viem for something else.
import { parseEther } from "viem";

class Indexer {
  getLogs() {
    return [];
  }

  dump() {
    return this.getLogs();
  }
}

const api = {
  getLogs(page: number) {
    return [page];
  },
};

export function run(indexer: Indexer, other) {
  indexer.dump();
  api.getLogs(1);
  other.getLogs(2);
  return parseEther("1");
}
