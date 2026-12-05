package main

import (
	"fmt"
	"net/http"

	"example.com/shop/internal/store"
	"example.com/shop/pricing"
)

func main() {
	http.HandleFunc("/checkout", checkout)
	_ = http.ListenAndServe(":8080", nil)
}

func checkout(w http.ResponseWriter, r *http.Request) {
	total := pricing.ApplyDiscount(10)
	e := &pricing.Engine{Rate: 1}
	_ = e.Total(total)
	_ = store.Save(total, "order")
	fmt.Fprintln(w, len(r.URL.Path), total)
}
