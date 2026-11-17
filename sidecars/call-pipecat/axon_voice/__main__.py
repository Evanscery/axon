"""Started by Axon's call-pipecat plugin: `python -m axon_voice --port <port>`.

Connects back to the plugin on loopback, says who it is with the token from the environment
(AXON_VOICE_TOKEN), loads the speech pipeline, and then serves one call at a time until
the plugin goes away.
"""

import argparse
import asyncio
import os
import sys

from loguru import logger

from axon_voice.link import AUDIO, Link

VERSION = 1


async def serve(port: int, token: str) -> int:
    reader, writer = await asyncio.open_connection("127.0.0.1", port)
    link = Link(reader, writer)
    await link.send({"type": "hello", "token": token, "version": VERSION})
    try:
        from axon_voice import call  # Pipecat and its models: seconds

        await asyncio.to_thread(call.warm)
    except Exception as e:
        logger.exception("the speech pipeline did not load")
        await link.send({"type": "failed", "message": f"{type(e).__name__}: {e}"})
        link.close()
        return 1
    await link.send({"type": "ready"})

    current = None
    try:
        while (message := await link.recv()) is not None:
            kind, body = message
            if kind == AUDIO:
                if current:
                    await current.heard(body)
            elif body.get("type") == "start":
                if current:
                    await current.close()
                current = call.Call(link, body)
                current.begin()
            elif body.get("type") == "stop":
                if current:
                    await current.close()
                    current = None
                await link.send({"type": "stopped"})
            elif current:
                current.answer(body)
    finally:
        if current:
            await current.close()
        link.close()
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(prog="axon_voice")
    parser.add_argument("--port", type=int, required=True)
    args = parser.parse_args()
    logger.remove()
    logger.add(sys.stderr, level=os.environ.get("AXON_VOICE_LOG", "INFO"), format="{level} {name}: {message}")
    return asyncio.run(serve(args.port, os.environ.get("AXON_VOICE_TOKEN", "")))


if __name__ == "__main__":
    sys.exit(main())
