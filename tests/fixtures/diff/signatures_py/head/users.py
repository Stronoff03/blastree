def find_user(uid, include_deleted=False):
    return _query(uid, include_deleted)


def _query(key, include_deleted):
    return db.get(key, deleted=include_deleted)
