use super::best;
use crate::ppl::table::tests::check;

/// Queries and what OpenSearch 3.10 answers.
const CASES: &[(&str, &str)] = &[
    (
        "source=lg | patterns m method=brain mode=aggregation buffer_limit=0 max_sample_count=1 | fields patterns_field, pattern_count",
        r#"patterns_field,pattern_count [["Verification succeeded <*> blk_<*>",2],["BLOCK* NameSystem.addStoredBlock: blockMap updated: <*IP*> is added to blk_<*> size <*>",2],["at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>",2],["<*> NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_<*>_<*>_r_<*>_<*>/part<*> blk_<*>",2],["PacketResponder failed <*> blk_<*>",2],["",1]]"#,
    ),
    (
        "source=lg | patterns m method=brain mode=aggregation variable_count_threshold=1 | fields patterns_field, pattern_count",
        r#"patterns_field,pattern_count [["Verification succeeded <*> blk_<*>",2],["BLOCK* NameSystem.addStoredBlock: blockMap updated: <*IP*> is added to blk_<*> size <*>",2],["at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>",2],["<*> NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_<*>_<*>_r_<*>_<*>/part<*> blk_<*>",2],["PacketResponder failed <*> blk_<*>",2],["",1]]"#,
    ),
    (
        "source=lg | patterns m method=brain mode=aggregation frequency_threshold_percentage=0.9 | fields patterns_field, pattern_count",
        r#"patterns_field,pattern_count [["PacketResponder failed for blk_<*>",2],["Verification succeeded for blk_<*>",2],["BLOCK* NameSystem.addStoredBlock: blockMap updated: <*IP*> is added to blk_<*> size <*>",2],["at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>",2],["BLOCK* NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_<*>_<*>_r_<*>_<*>/part<*> blk_<*>",2],["",1]]"#,
    ),
    (
        "source=lg | patterns m method=brain mode=aggregation variable_count_threshold=1 frequency_threshold_percentage=1.0 | fields patterns_field, pattern_count",
        r#"patterns_field,pattern_count [["Verification succeeded <*> blk_<*>",2],["BLOCK* NameSystem.addStoredBlock: blockMap updated: <*IP*> is added to blk_<*> size <*>",2],["at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>",2],["<*> NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_<*>_<*>_r_<*>_<*>/part<*> blk_<*>",2],["PacketResponder failed <*> blk_<*>",2],["",1]]"#,
    ),
    (
        "source=lg | patterns m method=brain mode=aggregation variable_count_threshold=0 | fields patterns_field, pattern_count",
        r#"patterns_field,pattern_count [["Verification succeeded <*> blk_<*>",2],["BLOCK* NameSystem.addStoredBlock: blockMap updated: <*IP*> is added to blk_<*> size <*>",2],["at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>",2],["<*> NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_<*>_<*>_r_<*>_<*>/part<*> blk_<*>",2],["PacketResponder failed <*> blk_<*>",2],["",1]]"#,
    ),
    (
        "source=lg | patterns m method=brain mode=aggregation buffer_limit=5 max_sample_count=1 show_numbered_token=true | fields patterns_field, pattern_count, tokens",
        r#"patterns_field,pattern_count,tokens [["PacketResponder failed for blk_<token1>",2,{"<token1>":["6996194389878584395"]}],["Verification succeeded for blk_<token1>",2,{"<token1>":["-1547954353065580372"]}],["BLOCK* NameSystem.addStoredBlock: blockMap updated: <token1> is added to blk_<token2> size <token3>",2,{"<token1>":["10.251.31.85:50010"],"<token2>":["-7017553867379051457"],"<token3>":["67108864"]}],["at <token1> user <token2> did (<token3>) x=<token4> y=<token5> <token6>",2,{"<token1>":["2024-01-02T03:04:05.123Z"],"<token2>":["5a7b1c9e-1111-2222-3333-444455556666"],"<token3>":["12"],"<token4>":["-5,"],"<token5>":["+7"],"<token6>":["0xFF"]}],["BLOCK* NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_<token1>_<token2>_r_<token3>_<token4>/part<token5> blk_<token6>",2,{"<token1>":["200811092030"],"<token2>":["0002"],"<token3>":["000296"],"<token4>":["0"],"<token5>":["-00296."],"<token6>":["-6620182933895093708"]}],["",1,{}]]"#,
    ),
    (
        "source=lg | patterns m mode=aggregation | fields patterns_field, pattern_count",
        r#"patterns_field,pattern_count [["",2],["<*> <*> <*> <*>_-<*>",2],["<*> <*> <*> <*>_<*>",2],["<*> <*>-<*>-<*> <*>:<*>:<*> <*> <*>-<*>-<*>-<*>-<*> <*> (<*>) <*>=-<*>, <*>=+<*> <*>",1],["<*> <*>-<*>-<*>:<*>:<*>.<*> <*> <*>-<*>-<*>-<*>-<*> <*> (<*>) <*>=-<*>, <*>=+<*> <*>",1],["<*>* <*>.<*>: /<*>/<*>/<*>/_<*>/_<*>_<*>_<*>_<*>_<*>_<*>/<*>-<*>. <*>_-<*>",1],["<*>* <*>.<*>: /<*>/<*>/<*>/_<*>/_<*>_<*>_<*>_<*>_<*>_<*>/<*>-<*>. <*>_<*>",1],["<*>* <*>.<*>: <*> <*>: <*>.<*>.<*>.<*>:<*> <*> <*> <*> <*>_-<*> <*> <*>",2]]"#,
    ),
    (
        "source=lg | patterns m by h mode=aggregation | fields h, patterns_field, pattern_count",
        r#"h,patterns_field,pattern_count [["a","",1],["a","<*> <*> <*> <*>_-<*>",1],["a","<*> <*> <*> <*>_<*>",1],["a","<*> <*>-<*>-<*>:<*>:<*>.<*> <*> <*>-<*>-<*>-<*>-<*> <*> (<*>) <*>=-<*>, <*>=+<*> <*>",1],["a","<*>* <*>.<*>: /<*>/<*>/<*>/_<*>/_<*>_<*>_<*>_<*>_<*>_<*>/<*>-<*>. <*>_-<*>",1],["a","<*>* <*>.<*>: <*> <*>: <*>.<*>.<*>.<*>:<*> <*> <*> <*> <*>_-<*> <*> <*>",1],["b","",1],["b","<*> <*> <*> <*>_-<*>",1],["b","<*> <*> <*> <*>_<*>",1],["b","<*> <*>-<*>-<*> <*>:<*>:<*> <*> <*>-<*>-<*>-<*>-<*> <*> (<*>) <*>=-<*>, <*>=+<*> <*>",1],["b","<*>* <*>.<*>: /<*>/<*>/<*>/_<*>/_<*>_<*>_<*>_<*>_<*>_<*>/<*>-<*>. <*>_<*>",1],["b","<*>* <*>.<*>: <*> <*>: <*>.<*>.<*>.<*>:<*> <*> <*> <*> <*>_-<*> <*> <*>",1]]"#,
    ),
    (
        "source=lg | patterns m by h mode=aggregation method=brain | fields h, patterns_field, pattern_count",
        r#"h,patterns_field,pattern_count [["a","Verification succeeded <*> blk_<*>",1],["a","BLOCK* NameSystem.addStoredBlock: blockMap updated: <*IP*> is added to blk_<*> size <*>",1],["a","at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>",1],["a","<*> NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_<*>_<*>_r_<*>_<*>/part<*> blk_<*>",1],["a","PacketResponder failed <*> blk_<*>",1],["b","",1],["b","Verification succeeded <*> blk_<*>",1],["b","BLOCK* NameSystem.addStoredBlock: blockMap updated: <*IP*> is added to blk_<*> size <*>",1],["b","at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>",1],["b","<*> NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_<*>_<*>_r_<*>_<*>/part<*> blk_<*>",1],["b","PacketResponder failed <*> blk_<*>",1]]"#,
    ),
    (
        "source=lg | patterns m by h method=brain | sort id | fields id, h, patterns_field",
        r#"id,h,patterns_field [[1,"a","Verification succeeded <*> blk_<*>"],[2,"b","Verification succeeded <*> blk_<*>"],[3,"a","BLOCK* NameSystem.addStoredBlock: blockMap updated: <*IP*> is added to blk_<*> size <*>"],[4,"b","BLOCK* NameSystem.addStoredBlock: blockMap updated: <*IP*> is added to blk_<*> size <*>"],[5,"a","<*> NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_<*>_<*>_r_<*>_<*>/part<*> blk_<*>"],[6,"b","<*> NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_<*>_<*>_r_<*>_<*>/part<*> blk_<*>"],[7,"a","PacketResponder failed <*> blk_<*>"],[8,"b","PacketResponder failed <*> blk_<*>"],[9,"a",""],[10,"b",""],[11,"a","at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>"],[12,"b","at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>"]]"#,
    ),
    (
        "source=lg | patterns m by n mode=aggregation pattern='.+' | fields n, patterns_field, pattern_count, sample_logs",
        r#"n,patterns_field,pattern_count,sample_logs [[0,"<*>",1,["Verification succeeded for blk_-1547954353065580372"]],[10,"<*>",1,["Verification succeeded for blk_6996194389878584395"]],[20,"<*>",1,["BLOCK* NameSystem.addStoredBlock: blockMap updated: 10.251.31.85:50010 is added to blk_-7017553867379051457 size 67108864"]],[30,"<*>",1,["BLOCK* NameSystem.addStoredBlock: blockMap updated: 10.251.107.19:50010 is added to blk_-3249711809227781266 size 67108864"]],[40,"<*>",1,["BLOCK* NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_200811092030_0002_r_000296_0/part-00296. blk_-6620182933895093708"]],[50,"<*>",1,["BLOCK* NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_200811092030_0002_r_000318_0/part-00318. blk_2096692261399680562"]],[60,"<*>",1,["PacketResponder failed for blk_6996194389878584395"]],[70,"<*>",1,["PacketResponder failed for blk_-1547954353065580372"]],[80,"",1,[]],[90,"",1,[""]],[100,"<*>",1,["at 2024-01-02T03:04:05.123Z user 5a7b1c9e-1111-2222-3333-444455556666 did (12) x=-5, y=+7 0xFF"]],[110,"<*>",1,["at 2024-01-03 03:04:06 user 5a7b1c9e-1111-2222-3333-444455556667 did (13) x=-6, y=+8 0xFE"]]]"#,
    ),
    (
        "source=lg | patterns m method=brain mode=aggregation show_numbered_token=true | fields tokens",
        r#"tokens [[{"<token1>":["for","for"],"<token2>":["-1547954353065580372","6996194389878584395"]}],[{"<token1>":["10.251.31.85:50010","10.251.107.19:50010"],"<token2>":["-7017553867379051457","-3249711809227781266"],"<token3>":["67108864","67108864"]}],[{"<token1>":["2024-01-02T03:04:05.123Z","2024-01-03 03:04:06"],"<token2>":["5a7b1c9e-1111-2222-3333-444455556666","5a7b1c9e-1111-2222-3333-444455556667"],"<token3>":["12","13"],"<token4>":["-5,","-6,"],"<token5>":["+7","+8"],"<token6>":["0xFF","0xFE"]}],[{"<token1>":["BLOCK*","BLOCK*"],"<token2>":["200811092030","200811092030"],"<token3>":["0002","0002"],"<token4>":["000296","000318"],"<token5>":["0","0"],"<token6>":["-00296.","-00318."],"<token7>":["-6620182933895093708","2096692261399680562"]}],[{"<token1>":["for","for"],"<token2>":["6996194389878584395","-1547954353065580372"]}],[{}]]"#,
    ),
    (
        "source=lg | patterns m mode=aggregation show_numbered_token=true | fields tokens | head 1",
        "tokens [[{}]]",
    ),
    (
        "source=lg | eval m = '   ' | patterns m mode=aggregation",
        r#"patterns_field,pattern_count,sample_logs [["   ",12,["   ","   ","   ","   ","   ","   ","   ","   ","   ","   "]]]"#,
    ),
    (
        "source=lg | eval m = '   ' | patterns m mode=aggregation show_numbered_token=true",
        r#"patterns_field,pattern_count,tokens,sample_logs [["",12,{},["   ","   ","   ","   ","   ","   ","   ","   ","   ","   "]]]"#,
    ),
    (
        "source=lg | eval m = '   ' | patterns m method=brain mode=aggregation show_numbered_token=true",
        r#"patterns_field,pattern_count,tokens,sample_logs [["",12,{},["   ","   ","   ","   ","   ","   ","   ","   ","   ","   "]]]"#,
    ),
    (
        "source=lg | eval m = '   ' | patterns m method=brain show_numbered_token=true | head 1 | fields patterns_field, tokens",
        r#"patterns_field,tokens [["",{}]]"#,
    ),
    (
        "source=lg | eval tokens = 1 | patterns m show_numbered_token=true | sort id | head 1",
        r#"h,id,t,m,n,patterns_field,tokens [["a",1,"Verification succeeded for blk_-1547954353065580372","Verification succeeded for blk_-1547954353065580372",0,"<token1> <token2> <token3> <token4>_-<token5>",{"<token1>":["Verification"],"<token2>":["succeeded"],"<token3>":["for"],"<token4>":["blk"],"<token5>":["1547954353065580372"]}]]"#,
    ),
    (
        "source=lg | sort id | patterns m | fields id, patterns_field",
        r#"id,patterns_field [[1,"<*> <*> <*> <*>_-<*>"],[2,"<*> <*> <*> <*>_<*>"],[3,"<*>* <*>.<*>: <*> <*>: <*>.<*>.<*>.<*>:<*> <*> <*> <*> <*>_-<*> <*> <*>"],[4,"<*>* <*>.<*>: <*> <*>: <*>.<*>.<*>.<*>:<*> <*> <*> <*> <*>_-<*> <*> <*>"],[5,"<*>* <*>.<*>: /<*>/<*>/<*>/_<*>/_<*>_<*>_<*>_<*>_<*>_<*>/<*>-<*>. <*>_-<*>"],[6,"<*>* <*>.<*>: /<*>/<*>/<*>/_<*>/_<*>_<*>_<*>_<*>_<*>_<*>/<*>-<*>. <*>_<*>"],[7,"<*> <*> <*> <*>_<*>"],[8,"<*> <*> <*> <*>_-<*>"],[9,""],[10,""],[11,"<*> <*>-<*>-<*>:<*>:<*>.<*> <*> <*>-<*>-<*>-<*>-<*> <*> (<*>) <*>=-<*>, <*>=+<*> <*>"],[12,"<*> <*>-<*>-<*> <*>:<*>:<*> <*> <*>-<*>-<*>-<*>-<*> <*> (<*>) <*>=-<*>, <*>=+<*> <*>"]]"#,
    ),
    (
        "source=lg | sort id | patterns m method=simple_pattern mode=label new_field='p' | fields id, p",
        r#"id,p [[1,"<*> <*> <*> <*>_-<*>"],[2,"<*> <*> <*> <*>_<*>"],[3,"<*>* <*>.<*>: <*> <*>: <*>.<*>.<*>.<*>:<*> <*> <*> <*> <*>_-<*> <*> <*>"],[4,"<*>* <*>.<*>: <*> <*>: <*>.<*>.<*>.<*>:<*> <*> <*> <*> <*>_-<*> <*> <*>"],[5,"<*>* <*>.<*>: /<*>/<*>/<*>/_<*>/_<*>_<*>_<*>_<*>_<*>_<*>/<*>-<*>. <*>_-<*>"],[6,"<*>* <*>.<*>: /<*>/<*>/<*>/_<*>/_<*>_<*>_<*>_<*>_<*>_<*>/<*>-<*>. <*>_<*>"],[7,"<*> <*> <*> <*>_<*>"],[8,"<*> <*> <*> <*>_-<*>"],[9,""],[10,""],[11,"<*> <*>-<*>-<*>:<*>:<*>.<*> <*> <*>-<*>-<*>-<*>-<*> <*> (<*>) <*>=-<*>, <*>=+<*> <*>"],[12,"<*> <*>-<*>-<*> <*>:<*>:<*> <*> <*>-<*>-<*>-<*>-<*> <*> (<*>) <*>=-<*>, <*>=+<*> <*>"]]"#,
    ),
    (
        "source=lg | sort id | patterns m method=simple_pattern pattern='[0-9]+' | fields id, patterns_field",
        r#"id,patterns_field [[1,"Verification succeeded for blk_-<*>"],[2,"Verification succeeded for blk_<*>"],[3,"BLOCK* NameSystem.addStoredBlock: blockMap updated: <*>.<*>.<*>.<*>:<*> is added to blk_-<*> size <*>"],[4,"BLOCK* NameSystem.addStoredBlock: blockMap updated: <*>.<*>.<*>.<*>:<*> is added to blk_-<*> size <*>"],[5,"BLOCK* NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_<*>_<*>_r_<*>_<*>/part-<*>. blk_-<*>"],[6,"BLOCK* NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_<*>_<*>_r_<*>_<*>/part-<*>. blk_<*>"],[7,"PacketResponder failed for blk_<*>"],[8,"PacketResponder failed for blk_-<*>"],[9,""],[10,""],[11,"at <*>-<*>-<*>T<*>:<*>:<*>.<*>Z user <*>a<*>b<*>c<*>e-<*>-<*>-<*>-<*> did (<*>) x=-<*>, y=+<*> <*>xFF"],[12,"at <*>-<*>-<*> <*>:<*>:<*> user <*>a<*>b<*>c<*>e-<*>-<*>-<*>-<*> did (<*>) x=-<*>, y=+<*> <*>xFE"]]"#,
    ),
    (
        "source=lg | patterns m mode=aggregation max_sample_count=0 | sort patterns_field",
        r#"patterns_field,pattern_count,sample_logs [["",2,[]],["<*> <*> <*> <*>_-<*>",2,[]],["<*> <*> <*> <*>_<*>",2,[]],["<*> <*>-<*>-<*> <*>:<*>:<*> <*> <*>-<*>-<*>-<*>-<*> <*> (<*>) <*>=-<*>, <*>=+<*> <*>",1,[]],["<*> <*>-<*>-<*>:<*>:<*>.<*> <*> <*>-<*>-<*>-<*>-<*> <*> (<*>) <*>=-<*>, <*>=+<*> <*>",1,[]],["<*>* <*>.<*>: /<*>/<*>/<*>/_<*>/_<*>_<*>_<*>_<*>_<*>_<*>/<*>-<*>. <*>_-<*>",1,[]],["<*>* <*>.<*>: /<*>/<*>/<*>/_<*>/_<*>_<*>_<*>_<*>_<*>_<*>/<*>-<*>. <*>_<*>",1,[]],["<*>* <*>.<*>: <*> <*>: <*>.<*>.<*>.<*>:<*> <*> <*> <*> <*>_-<*> <*> <*>",2,[]]]"#,
    ),
    (
        "source=lg | sort id | patterns m method=brain | fields id, patterns_field",
        r#"id,patterns_field [[1,"Verification succeeded <*> blk_<*>"],[2,"Verification succeeded <*> blk_<*>"],[3,"BLOCK* NameSystem.addStoredBlock: blockMap updated: <*IP*> is added to blk_<*> size <*>"],[4,"BLOCK* NameSystem.addStoredBlock: blockMap updated: <*IP*> is added to blk_<*> size <*>"],[5,"<*> NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_<*>_<*>_r_<*>_<*>/part<*> blk_<*>"],[6,"<*> NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_<*>_<*>_r_<*>_<*>/part<*> blk_<*>"],[7,"PacketResponder failed <*> blk_<*>"],[8,"PacketResponder failed <*> blk_<*>"],[9,""],[10,""],[11,"at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>"],[12,"at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>"]]"#,
    ),
    (
        "source=lg | patterns m method=brain mode=aggregation new_field='pp' | fields pp, pattern_count",
        r#"pp,pattern_count [["Verification succeeded <*> blk_<*>",2],["BLOCK* NameSystem.addStoredBlock: blockMap updated: <*IP*> is added to blk_<*> size <*>",2],["at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>",2],["<*> NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_<*>_<*>_r_<*>_<*>/part<*> blk_<*>",2],["PacketResponder failed <*> blk_<*>",2],["",1]]"#,
    ),
    (
        "source=lg | where id > 100 | patterns m method=brain mode=aggregation",
        "patterns_field,pattern_count,sample_logs []",
    ),
    (
        "source=lg | where id > 100 | patterns m",
        "h,id,t,m,n,patterns_field []",
    ),
    (
        "source=lg | where id = 9 | patterns m method=brain mode=aggregation",
        "patterns_field,pattern_count,sample_logs []",
    ),
    (
        "source=lg | where id = 9 | patterns m method=brain",
        r#"h,id,t,m,n,patterns_field [["a",9,null,null,80,""]]"#,
    ),
    (
        "source=lg | where id = 10 | patterns m method=brain mode=aggregation",
        r#"patterns_field,pattern_count,sample_logs [["",1,[""]]]"#,
    ),
    (
        "source=lg | sort id | head 2 | patterns t | fields id, patterns_field",
        r#"id,patterns_field [[1,"<*> <*> <*> <*>_-<*>"],[2,"<*> <*> <*> <*>_<*>"]]"#,
    ),
    (
        "source=lg | sort id | head 2 | patterns t method=brain | fields id, patterns_field",
        r#"id,patterns_field [[1,"Verification succeeded for blk_<*>"],[2,"Verification succeeded for blk_<*>"]]"#,
    ),
    (
        "source=lg | patterns n",
        "ExpressionEvaluationException: REPLACE function expects {[STRING,STRING,STRING]}, but got [INTEGER,STRING,STRING]",
    ),
    (
        "source=lg | patterns n method=brain",
        "ExpressionEvaluationException: INTERNAL_PATTERN_PARSER function expects {[STRING,ARRAY,BOOLEAN]|[STRING,STRING]|[STRING,ARRAY]}, but got [INTEGER,ARRAY,BOOLEAN]",
    ),
    (
        "source=lg | patterns zz",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "source=lg | patterns m by h, n mode=aggregation | head 1",
        r#"h,n,patterns_field,pattern_count,sample_logs [["a",0,"<*> <*> <*> <*>_-<*>",1,["Verification succeeded for blk_-1547954353065580372"]]]"#,
    ),
    (
        "source=lg | patterns m pattern='zzz' | sort id | head 1 | fields patterns_field",
        r#"patterns_field [["Verification succeeded for blk_-1547954353065580372"]]"#,
    ),
    (
        "source=lg | patterns lower(m) | sort id | head 1 | fields patterns_field",
        r#"patterns_field [["<*> <*> <*> <*>_-<*>"]]"#,
    ),
    (
        "source=lg | sort id | patterns m | head 1",
        r#"h,id,t,m,n,patterns_field [["a",1,"Verification succeeded for blk_-1547954353065580372","Verification succeeded for blk_-1547954353065580372",0,"<*> <*> <*> <*>_-<*>"]]"#,
    ),
    (
        "source=lg | patterns m new_field='m' | sort id | head 1",
        r#"h,id,t,n,m [["a",1,"Verification succeeded for blk_-1547954353065580372",0,"<*> <*> <*> <*>_-<*>"]]"#,
    ),
    (
        "source=lg | patterns m by h | sort id | head 1",
        r#"h,id,t,m,n,patterns_field [["a",1,"Verification succeeded for blk_-1547954353065580372","Verification succeeded for blk_-1547954353065580372",0,"<*> <*> <*> <*>_-<*>"]]"#,
    ),
    (
        "source=lg | eval patterns_field = 'x' | patterns m | sort id | head 1",
        r#"h,id,t,m,n,patterns_field [["a",1,"Verification succeeded for blk_-1547954353065580372","Verification succeeded for blk_-1547954353065580372",0,"<*> <*> <*> <*>_-<*>"]]"#,
    ),
    (
        "source=lg | patterns m method=brain mode=aggregation max_sample_count=3 variable_count_threshold=3 | stats sum(pattern_count)",
        "sum(pattern_count) [[11]]",
    ),
    (
        "source=lg | eval g = id % 3 | patterns m by g mode=aggregation method=brain | fields g, patterns_field, pattern_count",
        r#"g,patterns_field,pattern_count [[0,"BLOCK* NameSystem.addStoredBlock: blockMap updated: <*IP*> is added to blk_<*> size <*>",1],[0,"at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>",1],[0,"BLOCK* NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_<*>_<*>_r_<*>_<*>/part<*> blk_<*>",1],[1,"",1],[1,"PacketResponder failed for blk_<*>",1],[1,"Verification succeeded for blk_<*>",1],[1,"BLOCK* NameSystem.addStoredBlock: blockMap updated: <*IP*> is added to blk_<*> size <*>",1],[2,"PacketResponder failed for blk_<*>",1],[2,"Verification succeeded for blk_<*>",1],[2,"at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>",1],[2,"BLOCK* NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_<*>_<*>_r_<*>_<*>/part<*> blk_<*>",1]]"#,
    ),
    (
        "source=lg | where id >= 9 | patterns m by h mode=aggregation method=brain | fields h, patterns_field, pattern_count",
        r#"h,patterns_field,pattern_count [["a","at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>",1],["b","",1],["b","at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>",1]]"#,
    ),
    (
        "source=lg | where id >= 7 | patterns m by h mode=aggregation method=brain | fields h, patterns_field, pattern_count",
        r#"h,patterns_field,pattern_count [["a","PacketResponder failed for blk_<*>",1],["a","at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>",1],["b","",1],["b","PacketResponder failed for blk_<*>",1],["b","at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>",1]]"#,
    ),
    (
        "source=lg | patterns t by h mode=aggregation method=brain | fields h, patterns_field, pattern_count",
        r#"h,patterns_field,pattern_count [["a","Verification succeeded <*> blk_<*>",1],["a","BLOCK* NameSystem.addStoredBlock: blockMap updated: <*IP*> is added to blk_<*> size <*>",1],["a","at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>",1],["a","<*> NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_<*>_<*>_r_<*>_<*>/part<*> blk_<*>",1],["a","PacketResponder failed <*> blk_<*>",1],["b","",1],["b","Verification succeeded <*> blk_<*>",1],["b","BLOCK* NameSystem.addStoredBlock: blockMap updated: <*IP*> is added to blk_<*> size <*>",1],["b","at <*DATETIME*> user <*UUID*> did (<*>) x=<*> y=<*> <*>",1],["b","<*> NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_<*>_<*>_r_<*>_<*>/part<*> blk_<*>",1],["b","PacketResponder failed <*> blk_<*>",1]]"#,
    ),
    (
        "source=lg | patterns m pattern='' | head 1 | fields patterns_field",
        r#"patterns_field [["<*> <*> <*> <*>_-<*>"]]"#,
    ),
    (
        "source=lg | patterns zz.a",
        "IllegalArgumentException: Field [zz.a] not found.",
    ),
    (
        "source=lg | patterns m by zz mode=aggregation",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "source=lg | patterns m by zz method=brain",
        "IllegalArgumentException: Field [zz] not found.",
    ),
];

/// Where Edgewit answers otherwise (ADR 0417).
const OWN: &[(&str, &str)] = &[
    (
        "source=lg | patterns m by h mode=aggregation new_field='h' | head 2",
        r#"h,pattern_count,sample_logs [["",2,[""]],["<*> <*> <*> <*>_-<*>",2,["Verification succeeded for blk_-1547954353065580372","PacketResponder failed for blk_-1547954353065580372"]]]"#,
    ),
    (
        "source=lg | patterns m method=brain mode=aggregation frequency_threshold_percentage=1.5",
        "IllegalArgumentException: Threshold percentage must be between 0.0 and 1.0",
    ),
    (
        "source=lg | patterns m METHOD=BRAIN MODE=AGGREGATION | fields pattern_count",
        "pattern_count [[2],[2],[2],[2],[2],[1]]",
    ),
    (
        "source=lg | patterns m mode=aggregation max_sample_count=-1 | head 1",
        r#"patterns_field,pattern_count,sample_logs [["",2,[]]]"#,
    ),
    (
        "source=lg | patterns m pattern='(' | head 1",
        "ExpressionEvaluationException: Cannot resolve function: REPLACE, arguments: [STRING,STRING,STRING], caused by: Invalid regex pattern '(': [(] is not a regular expression Edgewit reads: Parsing error at position 1: Opening parenthesis without closing parenthesis",
    ),
    (
        "source=lg | patterns m mode=aggregation | fields patterns_field, pattern_count, sample_logs | sort - pattern_count, patterns_field | head 3",
        r#"patterns_field,pattern_count,sample_logs [["",2,[""]],["<*> <*> <*> <*>_-<*>",2,["Verification succeeded for blk_-1547954353065580372","PacketResponder failed for blk_-1547954353065580372"]],["<*> <*> <*> <*>_<*>",2,["Verification succeeded for blk_6996194389878584395","PacketResponder failed for blk_6996194389878584395"]]]"#,
    ),
    (
        "source=lg | patterns m by h mode=aggregation method=brain new_field='h' | head 2",
        r#"h,h0,pattern_count,sample_logs [["a","Verification succeeded <*> blk_<*>",1,["Verification succeeded for blk_-1547954353065580372"]],["a","BLOCK* NameSystem.addStoredBlock: blockMap updated: <*IP*> is added to blk_<*> size <*>",1,["BLOCK* NameSystem.addStoredBlock: blockMap updated: 10.251.31.85:50010 is added to blk_-7017553867379051457 size 67108864"]]]"#,
    ),
    (
        "source=lg | sort - id | patterns m mode=aggregation | head 1",
        r#"patterns_field,pattern_count,sample_logs [["",2,[""]]]"#,
    ),
    (
        "source=lg | patterns m mode=aggregation | patterns patterns_field | head 1",
        r#"pattern_count,sample_logs,patterns_field [[2,[""],""]]"#,
    ),
];

#[test]
fn the_commands_answer_as_opensearch_does() {
    check(CASES);
}

#[test]
fn some_answers_are_of_edgewit_alone() {
    check(OWN);
}

#[test]
fn a_numbered_place_is_shared_only_by_a_mark() {
    let pattern = |text: &str| -> Vec<String> { text.split(' ').map(str::to_owned).collect() };
    let found = [pattern("user <token1> left"), pattern("user ann came")];

    assert_eq!(best(&found, &pattern("user ann went")), Some(&found[1]));
    assert_eq!(best(&found, &pattern("user <*> went")), Some(&found[0]));
}
