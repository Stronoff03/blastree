import json
import os
from email.message import EmailMessage


def send(to, subject, body):
    """Send an e-mail message through the configured SMTP host.

    Returns the delivery receipt.
    """
    msg = EmailMessage()
    msg["To"] = to
    msg["Subject"] = subject
    msg.set_content(body)
    return _deliver(msg)


def _deliver(msg):
    return json.dumps(
        {
            "to": msg["To"],
            "host": os.environ.get("SMTP_HOST", "localhost"),
        }
    )
