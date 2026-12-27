package main

import "net/http"

func getOrder(w http.ResponseWriter, r *http.Request) {
	w.Write([]byte(`{"id":"` + r.PathValue("id") + `"}`))
}

func main() {
	http.HandleFunc("GET /orders/{id}", getOrder)
	http.ListenAndServe(":8080", nil)
}
