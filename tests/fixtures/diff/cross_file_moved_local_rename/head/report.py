from .formatting import _format_row


def build_report(rows):
    return "\n".join(_format_row(row) for row in rows)
