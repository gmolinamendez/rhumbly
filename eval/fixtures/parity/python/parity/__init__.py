from pathlib import Path
from typing import Protocol


class Worker(Protocol):
    def run(self) -> int: ...


class LocalWorker(Worker):
    def run(self) -> int:
        return 7


def parity_leaf() -> int:
    return 1


def parity_entry(worker: Worker) -> int:
    direct = parity_leaf()
    return direct + worker.run()
