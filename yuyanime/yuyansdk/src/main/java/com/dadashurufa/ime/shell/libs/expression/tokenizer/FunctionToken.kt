package com.dadashurufa.ime.shell.libs.expression.tokenizer

import com.dadashurufa.ime.shell.libs.expression.function.Function

class FunctionToken(@JvmField val function: Function) : Token(TOKEN_FUNCTION)
