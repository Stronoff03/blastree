import logging

TIMEOUT = 30
RETRIES = 3

logging.basicConfig(level=logging.INFO)


def timeout_for(attempt):
    return TIMEOUT * attempt
