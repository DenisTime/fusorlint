import { parseAbiItem, type Address, type PublicClient } from "viem";

const noted = parseAbiItem("event Noted(bytes32 indexed name, string note)");

// The notes this script has printed before. Its getLogs is the script's own, not viem's.
class PrintedNotes {
  private seen: string[] = [];

  add(note: string) {
    this.seen.push(note);
  }

  getLogs() {
    return [...this.seen];
  }
}

// Prints the notes attached to the names of a registry.
export async function printNotes(client: PublicClient, registry: Address) {
  const printed = new PrintedNotes();
  const logs = await client.getLogs({ address: registry, event: noted });
  for (const log of logs) {
    printed.add(log.args.note ?? "");
  }
  // client.getLogs() in a comment is not a call.
  return printed.getLogs();
}
