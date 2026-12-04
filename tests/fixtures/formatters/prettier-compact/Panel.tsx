import React, {
    useState,
    useMemo
} from 'react'
import type {Change} from './model'

type Props = {
    changes: Change[]
    title?: string
    onSelect?: (c: Change) => void
}

const CATEGORY_LABELS: {
    [k: string]: string
} = {
    breaking_api: 'Breaking API',
    behavioral: 'Behavioral',
    structural: 'Structural'
}

export function ChangeList({
    changes,
    title = 'Changes',
    onSelect
}: Props) {
    const [filter, setFilter] =
        useState<string | null>(null)
    const visible = useMemo(
        () =>
            changes.filter(
                c =>
                    !filter ||
                    c.category ===
                        filter
            ),
        [changes, filter]
    )
    if (changes.length === 0)
        return (
            <p className="empty">
                No changes.
            </p>
        )
    return (
        <section className="change-list">
            <h2>
                {title} (
                {visible.length})
            </h2>
            <div className="filters">
                {Object.keys(
                    CATEGORY_LABELS
                ).map(key => (
                    <button
                        key={key}
                        className={
                            key ===
                            filter
                                ? 'active'
                                : ''
                        }
                        onClick={() =>
                            setFilter(
                                key ===
                                    filter
                                    ? null
                                    : key
                            )
                        }
                    >
                        {
                            CATEGORY_LABELS[
                                key
                            ]
                        }
                    </button>
                ))}
            </div>
            <ul>
                {visible.map(change => (
                    <li
                        key={change.id}
                        onClick={() =>
                            onSelect?.(
                                change
                            )
                        }
                    >
                        <strong>
                            {change.symbol ??
                                '<module>'}
                        </strong>{' '}
                        <em>
                            {
                                change.action
                            }
                        </em>
                        {change.evidence
                            .length >
                            0 && (
                            <span className="count">
                                {
                                    change
                                        .evidence
                                        .length
                                }{' '}
                                evidence
                            </span>
                        )}
                    </li>
                ))}
            </ul>
            <footer>
                Showing {visible.length}{' '}
                of {changes.length}
            </footer>
        </section>
    )
}

export const Badge = ({
    category
}: {
    category: string
}) => (
    <span
        className={'badge ' + category}
        title={
            CATEGORY_LABELS[category] ??
            category
        }
    >
        {CATEGORY_LABELS[category] ||
            category}
    </span>
)

export default function Empty() {
    return (
        <>
            <p>Nothing to show</p>
        </>
    )
}
