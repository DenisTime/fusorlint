import type { Address } from "viem";

class Svc {
  getLogs(a: Address) {
    return a;
  }
}

export function f(svc: Svc, a: Address) {
  svc.getLogs(a);
}
