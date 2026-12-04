def _format_row(row):
    columns = []
    for value in row:
        columns.append(str(value).rjust(10))
    return " | ".join(columns)
