package parity

import "strings"

type Worker interface {
	Run() int
}

type LocalWorker struct{}

func (LocalWorker) Run() int {
	return 7
}

func parity_leaf() int {
	return 1
}

func parity_entry(worker Worker) int {
	direct := parity_leaf()
	return direct + worker.Run()
}

func parity_uncalled() int {
	return 0
}
