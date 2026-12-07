// Package generic has type parameters that shadow a real type name.
package generic

type Order struct{}

func First[Order any](items []Order) Order {
	return items[0]
}

type List[Order any] struct{ items []Order }

func (l *List[Order]) Push(v Order) {
	l.items = append(l.items, v)
}
