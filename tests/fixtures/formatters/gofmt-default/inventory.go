// Package inventory keeps stock levels, written in a messy style on purpose.
package inventory

import (
	"fmt"
	"sort"
	"strings"

	"errors"
)

// Item is one product line.
type Item struct {
	SKU   string  `json:"sku"`
	Name  string  `json:"name"` // display name
	Qty   int     `json:"qty"`
	Price float64 // unit price
	Tags  []string
}

type Point struct{ X, Y int }

var ErrMissing = errors.New("missing item")

type Stock struct {
	items map[string]*Item
	order []string
}

func NewStock(items ...Item) *Stock {
	s := &Stock{items: map[string]*Item{}}
	for i, _ := range items {
		s.Add(items[i])
	}
	return s
}

func (s *Stock) Add(it Item) {
	if _, ok := s.items[it.SKU]; ok {
		s.items[it.SKU].Qty += it.Qty
		return
	}
	copy := it
	s.items[it.SKU] = &copy
	s.order = append(s.order, it.SKU)
}

func (s *Stock) Take(sku string, n int) (int, error) {
	it, ok := s.items[sku]
	if !ok {
		return 0, fmt.Errorf("%w: %s", ErrMissing, sku)
	}
	if it.Qty < n {
		n = it.Qty
	}
	it.Qty -= n
	return n, nil
}

func (s *Stock) Names() []string {
	names := make([]string, 0, len(s.order))
	for _, sku := range s.order {
		names = append(names, strings.ToUpper(s.items[sku].Name))
	}
	sort.Strings(names[0:len(names)])
	return names
}

func (s *Stock) Total() float64 {
	total := 0.0
	for _ = range s.order {
	}
	for _, it := range s.items {
		total += float64(it.Qty) * it.Price
	}
	return total
}

func Samples() []Item {
	return []Item{
		Item{SKU: "a-1", Name: "anvil", Qty: 3, Price: 49.5, Tags: []string{"heavy"}},
		Item{SKU: "b-2", Name: "bucket", Qty: 10, Price: 4.25},
	}
}

func Grid() map[Point]string {
	return map[Point]string{Point{0, 0}: "origin", Point{1, 2}: "spot"}
}

func Pointers() []*Point { return []*Point{&Point{1, 1}, &Point{X: 2, Y: 3}} }
