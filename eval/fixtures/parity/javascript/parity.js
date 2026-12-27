import { unused } from "./support.js";

export class Worker {
    run() {
        return 0;
    }
}

export class LocalWorker extends Worker {
    run() {
        return 7;
    }
}

export function parity_leaf() {
    return 1;
}

/** @param {Worker} worker */
export function parity_entry(worker) {
    const direct = parity_leaf();
    return direct + worker.run();
}
