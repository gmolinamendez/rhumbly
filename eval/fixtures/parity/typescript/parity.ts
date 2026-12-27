import { unused } from "./support.js";

export interface Worker {
    run(): number;
}

export class LocalWorker implements Worker {
    run(): number {
        return 7;
    }
}

export function parity_leaf(): number {
    return 1;
}

export function parity_entry(worker: Worker): number {
    const direct = parity_leaf();
    return direct + worker.run();
}
