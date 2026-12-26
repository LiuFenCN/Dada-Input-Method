package com.dadashurufa.ime.engine

import com.dadashurufa.ime.shell.database.DataBaseKT
import com.dadashurufa.ime.shell.utils.StringUtils
import com.dadashurufa.ime.shell.utils.TimeUtils
import com.dadashurufa.ime.shell.libs.expression.ExpressionBuilder
import com.dadashurufa.ime.shell.prefs.AppPrefs.Companion.getInstance
import kotlin.math.roundToInt

object CustomEngine {
    fun parseExpressionAtEnd(input: String): String? {
        val expressionEndPattern = "((φ|π|pi|sin|cos|tan|cot|asin|acos|atan|sinh|cosh|tanh|abs|log|log1p|ceil|floor|sqrt|cbrt|pow|exp|expm|signum|csc|sec|csch|sech|coth|toradian|todegree|\\(|\\)|^|%|\\+|-|\\*|/|\\.|e|E|\\d)+)$".toRegex()
        return expressionEndPattern.find(input.removeSuffix("="))?.value
    }

    fun expressionCalculator(input: String, expression: String?):Array<String>{
        val results = mutableListOf<String>()
        if(!expression.isNullOrBlank() && expression.length < 500 && !StringUtils.isNumber(expression) && !StringUtils.isLetter(expression)){
            try {
                val evaluate = ExpressionBuilder(expression).build().evaluate()
                val  resultFloat = evaluate.toFloat()
                val  resultInt = evaluate.roundToInt()
                if(evaluate.compareTo(resultInt) == 0){
                    if(!input.endsWith("=")) results.add("=${resultInt}")
                    else results.add(resultInt.toString())
                } else {
                    val resultPercentage = "${(evaluate * 100).roundToInt()}%"
                    if(!input.endsWith("=")) {
                        results.add("=".plus(resultFloat))
                        results.add("≈".plus(resultInt))
                        if(evaluate < 10 && evaluate > 0.005) results.add("=${resultPercentage}")
                    } else {
                        results.add(resultFloat.toString())
                        if(evaluate < 10 && evaluate > 0.005) results.add(resultPercentage)
                    }
                }
            } catch (_:Exception){ }
        }
        results.addAll(arrayOf("=", "+", "-", "*", "/", "%", ".", ",", "'", "(", ")"))
        return results.toTypedArray()
    }

    fun predictAssociationWordsChinese(text: String):MutableList<String> {
        val associations = mutableListOf("，", "。")
        // 中文词语联想：从词典大二元组中获取上一个字的常见后继字
        if (text.isNotEmpty()) {
            val predictions = AssocData.predict(text.last(), 6)
            associations.addAll(0, predictions)
        }
        val suffixesDays = setOf("大前天", "前天", "昨天", "今天", "明天", "大后天", "后天")
        val suffixesExclamation = setOf("啊", "呀", "呐", "啦", "噢", "哇", "吧", "呗", "了")
        val suffixesQuestion = setOf("吗", "啊", "呢", "吧", "谁", "何", "什么", "哪", "几", "多少", "怎", "难道", "岂", "不")
        val days = suffixesDays.firstOrNull{ text.endsWith(it) }
        if(days != null)associations.addAll(0, TimeUtils.getData(days))
        else if(suffixesExclamation.any{ text.endsWith(it) }){ associations.add(0, "！") }
        else if(suffixesQuestion.any{ text.contains(it) }){ associations.add(0, "？") }
        return associations
    }

    fun processPhrase(text: String):MutableList<String> {
        val phrases = mutableListOf<String>()
        val chinesePredictionDate = getInstance().input.chinesePredictionDate.getValue()
        if(chinesePredictionDate) {
            phrases.addAll(DataBaseKT.instance.phraseDao().query(text).map { it.content })
            val suffixesDate = setOf("rq", "riqi", "PGPG", "PP")
            if (suffixesDate.any { it == text }) {
                phrases.addAll(TimeUtils.getData())
            }
            val suffixesTime = setOf("sj", "shijian", "PJ", "PGGJGAM")
            if (suffixesTime.any { it == text }) {
                phrases.addAll(TimeUtils.getTime())
            }
        }
        return phrases
    }
}