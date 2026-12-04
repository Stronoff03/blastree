def build_report(rows):
    return "\n".join(_format_row(row) for row in rows)


def _format_row(row):
    parts = []
    for cell in row:
        parts.append(str(cell).rjust(10))
    return " | ".join(parts)
