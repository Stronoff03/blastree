package models

type Repo struct {
	items map[string]*Order
}

func (r *Repo) Get(id string) *Order {
	return r.items[id]
}
