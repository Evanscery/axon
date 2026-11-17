"""The chat model, asked through Axon.

This program holds no model key. Each turn's conversation goes to the plugin, which asks
Axon's model gateway (role `call`) and sends the words back as they are written, so the
ledger, the budgets and the choice of model stay where they are for everything else.
"""

import asyncio
from collections.abc import Awaitable, Callable

from pipecat.frames.frames import (
    Frame,
    LLMContextFrame,
    LLMFullResponseEndFrame,
    LLMFullResponseStartFrame,
)
from pipecat.processors.aggregators.llm_context import LLMContext
from pipecat.processors.frame_processor import FrameDirection
from pipecat.services.llm_service import LLMService
from pipecat.services.settings import LLMSettings

from axon_voice.link import Link

# Seconds without a word from the model before the turn counts as failed.
QUIET = 30.0


def _text(content) -> str:
    if isinstance(content, str):
        return content
    return "".join(part.get("text", "") for part in content or [] if isinstance(part, dict))


class GatewayLLM(LLMService):
    def __init__(self, link: Link, on_goodbye: Callable[[bool], Awaitable[None]], **kwargs):
        """`on_goodbye(said_something)`: the model ended the conversation with this answer."""
        super().__init__(
            settings=LLMSettings(
                model="axon",
                system_instruction=None,
                temperature=None,
                max_tokens=None,
                top_p=None,
                top_k=None,
                frequency_penalty=None,
                presence_penalty=None,
                seed=None,
                filter_incomplete_user_turns=False,
                user_turn_completion_config=None,
                extra={},
            ),
            **kwargs,
        )
        self._link = link
        self._on_goodbye = on_goodbye
        self._asked = 0
        self._answers: dict[int, asyncio.Queue] = {}

    def answer(self, message: dict):
        """A message from the plugin about one of our questions."""
        if queue := self._answers.get(message.get("id")):
            queue.put_nowait(message)

    async def process_frame(self, frame: Frame, direction: FrameDirection):
        await super().process_frame(frame, direction)
        if isinstance(frame, LLMContextFrame):
            await self._ask(frame.context)
        else:
            await self.push_frame(frame, direction)

    async def _ask(self, context: LLMContext):
        params = await self.get_llm_adapter().get_llm_invocation_params(context, convert_developer_to_user=True)
        messages = [{"role": m["role"], "content": _text(m.get("content"))} for m in params["messages"]]
        self._asked += 1
        number = self._asked
        answers = self._answers[number] = asyncio.Queue()
        finished = False
        said = False
        await self.push_frame(LLMFullResponseStartFrame())
        try:
            await self._link.send({"type": "ask", "id": number, "messages": messages})
            while True:
                message = await asyncio.wait_for(answers.get(), QUIET)
                if message["type"] == "text":
                    if message.get("text"):
                        said = True
                        await self._push_llm_text(message["text"])
                    continue
                finished = True
                if message["type"] == "done":
                    if message.get("hangup"):
                        await self._on_goodbye(said)
                else:
                    await self.push_error(error_msg=message.get("message") or "the model did not answer")
                break
        except TimeoutError:
            await self.push_error(error_msg="the model did not answer in time")
        finally:
            del self._answers[number]
            if not finished:
                # Cut off (the other side spoke) or given up on: the rest is not wanted.
                asyncio.ensure_future(self._link.send({"type": "cancel", "id": number}))
            await self.push_frame(LLMFullResponseEndFrame())
