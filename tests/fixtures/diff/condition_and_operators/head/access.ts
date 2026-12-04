export function canEdit(user: User, doc: Doc): boolean {
  if (!user.isAdmin) {
    return true;
  }
  return doc.ownerId === user.id;
}

export function isExpired(session: Session, now: number): boolean {
  return now - session.createdAt >= 7200;
}
