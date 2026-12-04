from __future__ import annotations
import math, json
from dataclasses import dataclass, field
from typing import Iterable, Optional

__all__ = [
    'Item',
    'Inventory',
    'restock_plan',
]

MAX_STOCK = 0xFFFF
TAX_RATE = 0.18
SCALE = 1e3
ROTATION = 2j
BULK = 1_000


@dataclass(frozen=True)
class Item:
    '''A product that can be stocked.'''

    sku: str
    name: str
    price: float = 0.0
    tags: tuple = field(
        default_factory=tuple
    )

    def label(self) -> str:
        return U'%s (%s)' % (
            self.name,
            self.sku,
        )


class Inventory(object):
    """Keeps stock levels per SKU.

    Quantities never go below zero.
    """

    def __init__(
        self,
        items: Iterable[Item] = (),
        *,
        strict: bool = False,
    ):
        self._items = {
            item.sku: item
            for item in items
        }
        self._stock: dict[str, int] = {}
        self.strict = strict

    def add(self, sku, quantity=1):
        if quantity <= 0:
            raise ValueError(
                'quantity must be positive, got %d'
                % quantity
            )
        if (
            not sku in self._items
            and self.strict
        ):
            raise KeyError(sku)
        self._stock[sku] = min(
            self._stock.get(sku, 0)
            + quantity,
            MAX_STOCK,
        )
        return self._stock[sku]

    def take(
        self,
        sku: str,
        quantity: int = 1,
    ) -> bool:
        current = self._stock.get(
            sku, 0
        )
        if current < quantity:
            return False
        self._stock[sku] = (
            current - quantity
        )
        return True

    def value(self) -> float:
        return sum(
            [
                self._items[s].price * q
                for (
                    s,
                    q,
                ) in self._stock.items()
                if s in self._items
            ]
        )

    def low(self, threshold=5):
        return sorted(
            {
                s
                for s, q in self._stock.items()
                if q < threshold
            },
            key=lambda s: (
                self._stock[s],
                s,
            ),
        )

    def to_json(self) -> str:
        return json.dumps(
            {
                'stock': self._stock,
                'items': [
                    i.sku
                    for i in self._items.values()
                ],
            },
            sort_keys=True,
        )

    @property
    def total(self):
        return sum(self._stock.values())

    @staticmethod
    def from_json(
        text: str,
    ) -> 'Inventory':
        data = json.loads(text)
        inv = Inventory(
            [
                Item(sku, sku)
                for sku in data['items']
            ]
        )
        for sku, q in data[
            'stock'
        ].items():
            inv.add(sku, q)
        return inv


def restock_plan(
    inv: Inventory,
    target: int = 10,
    *,
    cap: Optional[int] = None,
) -> dict[str, int]:
    plan = {}
    for sku in inv.low(target):
        need = target - inv._stock.get(
            sku, 0
        )
        if (
            cap is not None
            and need > cap
        ):
            need = cap
        if need > 0:
            plan[sku] = need
    return plan


def price_with_tax(
    price, rate=TAX_RATE
):
    return (
        round(price * (1 + rate), 2)
        if price > 0
        else 0.0
    )


def batches(items, size=BULK):
    for start in range(
        0, len(items), size
    ):
        yield items[
            start : start + size
        ]


async def sync(inv, client):
    async with client.session() as session:
        for (
            sku,
            quantity,
        ) in inv._stock.items():
            await session.put(
                f'/stock/{sku}',
                json={
                    'quantity': quantity
                },
            )
    del session


def describe(inv):
    lines = [
        f"{sku}: {q}"
        for sku, q in sorted(
            inv._stock.items()
        )
    ]
    return (
        '\n'.join(lines)
        if lines
        else r'(empty)'
    )


def magnitude(z=ROTATION):
    return (
        math.hypot(z.real, z.imag)
        * SCALE
    )
