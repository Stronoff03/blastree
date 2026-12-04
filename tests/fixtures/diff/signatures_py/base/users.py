def find_user(user_id, include_deleted=False):
    return _query(user_id, include_deleted)


def _query(user_id, include_deleted):
    return db.get(user_id, deleted=include_deleted)
