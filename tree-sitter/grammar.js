const PREC = {
  block: 1,
  cast: 1,
  or: 2,
  and: 3,
  compare: 4,
  add: 5,
  multiply: 6,
  unary: 7,
  call: 8,
};

module.exports = grammar({
  name: 'garden',

  extras: $ => [
    /[\s\uFEFF\u2060\u200B]+/,
    $.comment,
  ],

  word: $ => $.identifier,

  rules: {
    source_file: $ => repeat($._item),

    _item: $ => choice(
      $.import_statement,
      $.let_statement,
      $.function_declaration,
      $.extern_declaration,
      $.expression,
    ),

    comment: _ => token(seq('#', optional(/[^!\n].*/))),

    doc_comment: _ => token(seq('#!', /.*/)),

    doc_comments: $ => repeat1($.doc_comment),

    import_statement: $ => seq(
      'import',
      choice(
        $.string,
        seq('(', repeat1($.string), ')'),
      ),
    ),

    let_statement: $ => seq(
      optional($.doc_comments),
      'let',
      choice($.identifier, '_'),
      '=',
      $.expression,
    ),

    function_declaration: $ => seq(
      optional($.doc_comments),
      'fn',
      $.identifier,
      '(',
      repeat($.parameter),
      ')',
      optional($.type),
      $.block,
    ),

    extern_declaration: $ => seq(
      optional($.doc_comments),
      'extern',
      $.string,
      '{',
      repeat($.extern_function_declaration),
      '}',
    ),

    extern_function_declaration: $ => seq(
      optional($.doc_comments),
      'fn',
      $.identifier,
      '(',
      repeat($.parameter),
      ')',
      optional($.type),
    ),

    parameter: $ => seq(
      $.identifier,
      ':',
      $.type,
    ),

    block: $ => prec(PREC.block, seq(
      '{',
      repeat($._item),
      '}',
    )),

    match_expression: $ => seq(
      'match',
      '{',
      repeat($.match_arm),
      '}',
    ),

    match_arm: $ => choice(
      seq($.expression, $.block),
      seq('_', $.block),
    ),

    expression: $ => choice(
      $.match_expression,
      $.cast_expression,
      $.binary_expression,
      $.unary_expression,
      $.try_expression,
      $.result_expression,
      $.call_expression,
      $.field_expression,
      $.index_expression,
      $.primary_expression,
    ),

    cast_expression: $ => prec.left(PREC.cast, seq(
      $.expression,
      'as',
      $.type,
    )),

    binary_expression: $ => choice(
      prec.left(PREC.compare, seq($.expression, choice('==', '!=', '<', '>', '<=', '>='), $.expression)),
      prec.left(PREC.or, seq($.expression, '|', $.expression)),
      prec.left(PREC.and, seq($.expression, '&', $.expression)),
      prec.left(PREC.add, seq($.expression, choice('+', '-'), $.expression)),
      prec.left(PREC.multiply, seq($.expression, choice('*', '/', '%'), $.expression)),
    ),

    unary_expression: $ => prec.right(PREC.unary, seq(
      choice('+', '-'),
      $.expression,
    )),

    try_expression: $ => prec.right(PREC.unary, seq(
      'try',
      $.expression,
    )),

    result_expression: $ => seq(
      choice('Ok', 'Err'),
      '(',
      optional($.expression),
      ')',
    ),

    call_expression: $ => prec.left(PREC.call, seq(
      choice(
        $.identifier,
        $.field_expression,
      ),
      '(',
      repeat($.expression),
      ')',
    )),

    field_expression: $ => prec.left(PREC.call, seq(
      $.expression,
      '.',
      $.identifier,
    )),

    index_expression: $ => prec.left(PREC.call, seq(
      $.expression,
      '.',
      '[',
      $.expression,
      ']',
    )),

    primary_expression: $ => choice(
      $.identifier,
      $.string,
      $.number,
      $.boolean,
      $.array,
      $.record,
      seq('(', $.expression, ')'),
    ),

    array: $ => seq(
      '[',
      repeat($.expression),
      ']',
    ),

    record: $ => seq(
      '{',
      repeat($.record_field),
      '}',
    ),

    record_field: $ => seq(
      $.identifier,
      ':',
      $.expression,
    ),

    boolean: $ => choice('true', 'false'),

    number: $ => token(choice(
      /\d+\.\d+/,
      /\d+/,
    )),

    string: $ => token(seq(
      '"',
      repeat(choice(
        /[^"\\\n]/,
        /\\./,
      )),
      '"',
    )),

    identifier: $ => /[A-Za-z_][A-Za-z0-9_]*/,

    type: $ => choice(
      $.type_atom,
      $.foreign_type,
      $.result_type,
      $.array_type,
      $.record_type,
    ),

    type_atom: $ => choice('Str', 'Int', 'Double', 'Bool', 'Void'),

    foreign_type: $ => seq(
      'Foreign',
      '<',
      $.type_identifier,
      '>',
    ),

    result_type: $ => seq(
      'Result',
      '<',
      optional(seq($.type, optional($.type))),
      '>',
    ),

    array_type: $ => seq(
      'Array',
      '<',
      $.type,
      '>',
    ),

    record_type: $ => seq(
      'Record',
      '<',
      repeat($.record_type_field),
      '>',
    ),

    record_type_field: $ => seq(
      $.identifier,
      ':',
      $.type,
    ),

    type_identifier: $ => $.identifier,
  },
});
