// A file with functions that share names with library calls.
export function getLogs(items: string[]) {
  return items.filter((x) => x.length > 0);
}

export function multicall(fns: Array<() => void>) {
  fns.forEach((f) => f());
}
