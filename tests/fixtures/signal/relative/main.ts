import { client } from "./client";

export async function logs() {
  return client.getLogs();
}
