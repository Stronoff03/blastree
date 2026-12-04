import os
import json
from email.message import EmailMessage


def send(to, subject, body):
    """Send a mail."""
    msg = EmailMessage()
    msg['To'] = to
    msg['Subject'] = subject
    msg.set_content(body)
    return _deliver(msg)


def _deliver(msg):
    # TODO: retry
    return json.dumps({'to': msg['To'], 'host': os.environ.get('SMTP_HOST', 'localhost')})
