# Type parameters that shadow the `Order` class: none of these is an edge.
def first[Order](items: list[Order]) -> Order | None:
    return items[0] if items else None


class Box[Order]:
    def get(self) -> Order:
        raise NotImplementedError
