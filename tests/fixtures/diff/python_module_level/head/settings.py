import logging

TIMEOUT = 60
RETRIES = 3

logging.basicConfig(level=logging.DEBUG)


def timeout_for(attempt):
    return TIMEOUT * attempt
