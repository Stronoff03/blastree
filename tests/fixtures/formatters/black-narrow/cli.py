#!/usr/bin/env python3
'''Command line entry point.'''

import sys, os
import argparse
from .inventory import (
    Inventory,
    Item,
    restock_plan,
)

DEFAULTS = {
    'target': 10,
    "cap": None,
    'verbose': False,
}


def build_parser():
    parser = argparse.ArgumentParser(
        prog='inventory',
        description="Manage stock levels.",
    )
    parser.add_argument(
        'path', help='inventory file'
    )
    parser.add_argument(
        '--target',
        type=int,
        default=DEFAULTS['target'],
        help='restock target per SKU',
    )
    parser.add_argument(
        '--cap',
        type=int,
        default=DEFAULTS['cap'],
    )
    parser.add_argument(
        '-v',
        '--verbose',
        action='store_true',
    )
    return parser


def load(path):
    if not os.path.exists(path):
        return Inventory()
    with open(
        path, encoding='utf-8'
    ) as f:
        return Inventory.from_json(
            f.read()
        )


def main(argv=None):
    args = build_parser().parse_args(
        argv
    )
    inv = load(args.path)
    plan = restock_plan(
        inv, args.target, cap=args.cap
    )
    if not plan:
        print('nothing to restock')
        return 0
    width = max(
        len(sku) for sku in plan
    )
    for sku, quantity in sorted(
        plan.items(),
        key=lambda kv: (-kv[1], kv[0]),
    ):
        print(
            f'{sku:<{width}}  {quantity:>4}',
            file=sys.stdout,
        )
    if args.verbose:
        print(
            'total units: %d'
            % sum(plan.values()),
            file=sys.stderr,
        )
    return (
        0
        if all(
            0 < q <= args.target
            for q in plan.values()
        )
        else 1
    )


def counter():
    count = 0

    def bump(step=1):
        nonlocal count
        count += step
        return count

    return bump


def classify(n):
    if n < 0:
        return 'negative'
    elif 0 <= n < 10:
        return 'small'
    elif n < 100:
        return 'medium'
    else:
        return 'large'


def pairs(xs):
    return [
        (a, b)
        for a in xs
        for b in xs
        if a < b
    ]


def first(xs, default=None):
    if (n := len(xs)) > 0:
        return xs[0]
    return default


if __name__ == '__main__':
    sys.exit(main())
