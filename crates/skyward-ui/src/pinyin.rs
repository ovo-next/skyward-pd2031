//! A pinyin input method for the on-screen keyboard: type Latin letters,
//! see Chinese candidates for the first syllable, tap one (or Space for
//! the first) to put it in. The dictionary is the generated
//! [`crate::pinyin_dict::PINYIN_TABLE`] (mozillazg/pinyin-data, toneless,
//! common CJK block), re-sorted by corpus frequency so the characters a
//! user actually types come first within a syllable, with rare and
//! traditional-variant characters at the end. The bar offers up to
//! [`CANDIDATES_SHOWN`] candidates at once, in a single row that swipes
//! sideways: about five fit on the panel at once, the rest are a swipe
//! away. For two or more syllables whole words come first (see
//! [`Pinyin::candidate_list`]); a single syllable offers its common
//! characters first, in the dictionary's frequency order.
//!
//! The buffer is one or more syllables long. Space takes the whole
//! phrase at once when two or more syllables are whole — `nihao` +
//! Space gives 你好 — and the bar offers that phrase as its first chip,
//! with the first syllable's own characters after it, so picking one
//! character at a time still works: tapping 你 leaves `hao` for 好. A
//! syllable is the longest prefix of the buffer that is a dictionary
//! key, so the buffer only offers once a whole syllable is there and a
//! longer one is never cut short (`zhong` is one syllable, not `zho` +
//! `ng`).

use crate::pinyin_dict::PINYIN_TABLE;
use crate::widgets::{Cap, Layer};

/// How many candidates the bar above the keyboard offers at once.
/// The bar is a single row while pinyin is on, and it swipes sideways,
/// so twenty are offered even though only about five fit on the panel.
pub const CANDIDATES_SHOWN: usize = 20;

/// The pinyin state, kept on the app's [`crate::app::State`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pinyin {
    /// Pinyin mode is on: letters go to the buffer, not straight in.
    pub enabled: bool,
    /// The letters typed so far, not yet committed.
    pub buffer: String,
    /// How far the candidate bar has been swiped left, in pixels: the
    /// candidates slide by this much, so the ones past the panel's edge
    /// come into view. It belongs to the buffer's first syllable, so
    /// every change to the buffer puts it back to nought.
    pub scroll: i32,
}

/// The characters for one syllable, in candidate order, or `None` when
/// the syllable is not in the dictionary.
pub fn lookup(syllable: &str) -> Option<&'static str> {
    // Spellings people type that are no dictionary syllable: the
    // hum as ng/m/n, and v for ü after j/q/x/y as after l/n.
    match syllable {
        "ng" | "m" | "n" => return Some("嗯"),
        "jv" => return lookup("ju"),
        "qv" => return lookup("qu"),
        "xv" => return lookup("xu"),
        "yv" => return lookup("yu"),
        _ => {}
    }
    PINYIN_TABLE
        .binary_search_by_key(&syllable, |&(syl, _)| syl)
        .ok()
        .map(|i| PINYIN_TABLE[i].1)
}

/// The first syllable of `buffer`: the longest prefix that is a
/// dictionary key, and how many of the buffer's bytes it takes. `None`
/// while no whole syllable is there yet.
pub fn first_syllable(buffer: &str) -> Option<(&'static str, usize)> {
    // A syllable is at most six letters long (`zhuang`, `shuang`).
    let max = buffer.len().min(6);
    for len in (1..=max).rev() {
        // Only split on an ASCII boundary; the buffer is letters only.
        if !buffer.is_char_boundary(len) {
            continue;
        }
        if let Some(chars) = lookup(&buffer[..len]) {
            return Some((chars, len));
        }
    }
    None
}

/// Split `buffer` into whole syllables and the trailing letters that
/// do not yet make a syllable: `nihao` is `ni` + `hao` with no tail,
/// `nih` is `ni` with tail `h`, and a buffer with no syllable at all
/// (`xyz`) is no syllables with the whole buffer as the tail.
///
/// The split covers as much of the buffer as it can, preferring
/// longer syllables and then fewer of them (`xian` is one syllable,
/// not `xi` + `an`).  A plain longest-prefix walk is not enough: it
/// cuts `qunian` as `qun` + tail `ian` and `nanguo` as `nang` + tail
/// `uo`, so 去年 and 难过 could never be offered, where the
/// backtracking split finds `qu` + `nian` and `nan` + `guo`.  When
/// the whole buffer is a phrase-table word, the split follows the
/// word's characters, so `keneng` is `ke` + `neng` (可能), not the
/// equally whole `ken` + `eng`.
pub fn segment(buffer: &str) -> (Vec<&str>, &str) {
    if let Some(word) = phrase_for(buffer) {
        if let Some(syllables) = split_for_word(buffer, word) {
            return (syllables, "");
        }
    }
    // Best split of each suffix, by covered bytes then syllable
    // count, longest first syllable winning ties.  The buffer is a
    // few typed letters, so a memoised walk is plenty.
    fn best<'a>(
        buffer: &'a str,
        at: usize,
        memo: &mut [Option<(usize, Vec<&'a str>)>],
    ) -> (usize, Vec<&'a str>) {
        if at >= buffer.len() {
            return (0, Vec::new());
        }
        if let Some(done) = &memo[at] {
            return done.clone();
        }
        let mut chosen: (usize, Vec<&str>) = (0, Vec::new());
        for len in (1..=6.min(buffer.len() - at)).rev() {
            if !buffer.is_char_boundary(at + len) || lookup(&buffer[at..at + len]).is_none() {
                continue;
            }
            let (covered, rest) = best(buffer, at + len, memo);
            let covered = covered + len;
            if covered > chosen.0 || (covered == chosen.0 && rest.len() + 1 < chosen.1.len()) {
                let mut syllables = vec![&buffer[at..at + len]];
                syllables.extend(rest);
                chosen = (covered, syllables);
            }
        }
        memo[at] = Some(chosen.clone());
        chosen
    }
    let mut memo = vec![None; buffer.len()];
    let (covered, syllables) = best(buffer, 0, &mut memo);
    (syllables, &buffer[covered..])
}

/// Split `buffer` into one syllable per character of `word`, each
/// syllable a dictionary key holding its character: `keneng` for
/// 可能 is `ke` + `neng`.  `None` when no such split exists.
fn split_for_word<'a>(buffer: &'a str, word: &str) -> Option<Vec<&'a str>> {
    fn walk<'a>(buffer: &'a str, at: usize, chars: &[char], out: &mut Vec<&'a str>) -> bool {
        if chars.is_empty() {
            return at == buffer.len();
        }
        for len in (1..=6.min(buffer.len() - at)).rev() {
            if !buffer.is_char_boundary(at + len) {
                continue;
            }
            let syllable = &buffer[at..at + len];
            if lookup(syllable).is_some_and(|held| held.contains(chars[0])) {
                out.push(syllable);
                if walk(buffer, at + len, &chars[1..], out) {
                    return true;
                }
                out.pop();
            }
        }
        false
    }
    let chars: Vec<char> = word.chars().collect();
    let mut out = Vec::new();
    walk(buffer, 0, &chars, &mut out).then_some(out)
}

/// Whole words the bar offers as one chip, keyed by the joined
/// pinyin of their syllables, most-used first: table order is the
/// rank among words sharing a key (`tamen` is 他们, then 她们, then
/// 它们) and among completions of a part-typed key. These override
/// the phrase the first candidates would compose, for the words
/// where that composition comes out wrong — `shihou` would compose
/// to 是候 (the first candidate of `shi` is 是), `difang` to 的方,
/// `xianzai` to 先在 — and as belt and braces for the common words
/// where composition already agrees. Some seven hundred frequent
/// two- and three-character words; the syllable dictionary, with
/// its curated common-character head, does the rest.
static PHRASE_TABLE: &[(&str, &str)] = &[
    ("woshi", "我是"),
    ("haoma", "好吗"),
    ("dianshi", "电视"),
    ("yisheng", "医生"),
    ("hushi", "护士"),
    ("jingcha", "警察"),
    ("fuqin", "父亲"),
    ("muqin", "母亲"),
    ("gege", "哥哥"),
    ("jiejie", "姐姐"),
    ("didi", "弟弟"),
    ("meimei", "妹妹"),
    ("mama", "妈妈"),
    ("baba", "爸爸"),
    ("haizi", "孩子"),
    ("nanren", "男人"),
    ("fandian", "饭店"),
    ("yaodian", "药店"),
    ("binguan", "宾馆"),
    ("jichang", "机场"),
    ("zhuyi", "注意"),
    ("qishi", "其实"),
    ("yuanlai", "原来"),
    ("banfa", "办法"),
    ("fangfa", "方法"),
    ("yuanyin", "原因"),
    ("jieguo", "结果"),
    ("jihui", "机会"),
    ("renshi", "认识"),
    ("biyao", "必要"),
    ("tongyi", "统一"),
    ("gaosu", "高速"),
    ("youyong", "有用"),
    ("changan", "长按"),
    ("jinian", "纪念"),
    ("yiyi", "意义"),
    ("eryi", "而已"),
    ("nanyi", "难以"),
    ("gongyi", "公益"),
    ("xinyi", "心意"),
    ("sange", "三个"),
    ("sige", "四个"),
    ("wuge", "五个"),
    ("liuge", "六个"),
    ("qige", "七个"),
    ("bage", "八个"),
    ("jiuge", "九个"),
    ("shige", "十个"),
    ("xian", "西安"),
    ("jinan", "济南"),
    ("fangan", "方案"),
    ("fangan", "反感"),
    ("renai", "热爱"),
    ("hunan", "湖南"),
    ("henan", "河南"),
    ("yunnan", "云南"),
    ("hainan", "海南"),
    ("beijing", "北京"),
    ("shanghai", "上海"),
    ("guangzhou", "广州"),
    ("shenzhen", "深圳"),
    ("xiamen", "厦门"),
    ("dongguan", "东关"),
    ("nanjing", "南京"),
    ("wuhan", "武汉"),
    ("chongqing", "重庆"),
    ("hangzhou", "杭州"),
    ("tianjin", "天津"),
    ("taiwan", "台湾"),
    ("xianggang", "香港"),
    ("aomen", "澳门"),
    ("shuaji", "刷机"),
    ("gujian", "固件"),
    ("neihe", "内核"),
    ("qudong", "驱动"),
    ("shuaxin", "刷新"),
    ("jiami", "加密"),
    ("jiemi", "解密"),
    ("fenqu", "分区"),
    ("guazai", "挂载"),
    ("jingxiang", "镜像"),
    ("buding", "补丁"),
    ("zhongduan", "终端"),
    ("mingling", "命令"),
    ("rizhi", "日志"),
    ("heiping", "黑屏"),
    ("huaping", "花屏"),
    ("chumo", "触摸"),
    ("zhiwen", "指纹"),
    ("dianliang", "电量"),
    ("lanya", "蓝牙"),
    ("houxuan", "候选"),
    ("ciku", "词库"),
    ("shurufa", "输入法"),
    ("deshihou", "的时候"),
    ("pengyou", "朋友"),
    ("yiyuan", "医院"),
    ("xuexiao", "学校"),
    ("buhaoyisi", "不好意思"),
    ("feijichang", "飞机场"),
    ("haochi", "好吃"),
    ("haokan", "好看"),
    ("haoting", "好听"),
    ("xiexie", "谢谢"),
    ("zhongguo", "中国"),
    ("jinnian", "今年"),
    ("yihou", "以后"),
    ("yiyang", "一样"),
    ("xixi", "嘻嘻"),
    ("shijian", "时间"),
    ("shijie", "世界"),
    ("nage", "哪个"),
    ("nali", "哪里"),
    ("woshi", "卧室"),
    ("haoma", "号码"),
    ("youyong", "游泳"),
    ("changan", "长安"),
    ("shangxue", "上学"),
    ("weixin", "微信"),
    ("weixiu", "维修"),
    ("zhuyi", "主义"),
    ("ganma", "干嘛"),
    ("nihao", "你好"),
    ("women", "我们"),
    ("nimen", "你们"),
    ("tamen", "他们"),
    ("tamen", "她们"),
    ("tamen", "它们"),
    ("dajia", "大家"),
    ("keyi", "可以"),
    ("keyi", "刻意"),
    ("meiyou", "没有"),
    ("shenme", "什么"),
    ("zenme", "怎么"),
    ("weishenme", "为什么"),
    ("zenmeyang", "怎么样"),
    ("zhege", "这个"),
    ("nage", "那个"),
    ("zheli", "这里"),
    ("nali", "那里"),
    ("xianzai", "现在"),
    ("jintian", "今天"),
    ("mingtian", "明天"),
    ("zuotian", "昨天"),
    ("houtian", "后天"),
    ("zaoshang", "早上"),
    ("shangwu", "上午"),
    ("zhongwu", "中午"),
    ("xiawu", "下午"),
    ("wanshang", "晚上"),
    ("shihou", "时候"),
    ("shihou", "事后"),
    ("shijian", "事件"),
    ("shijian", "实践"),
    ("xingqi", "星期"),
    ("xihuan", "喜欢"),
    ("zhidao", "知道"),
    ("zhidao", "指导"),
    ("buzhidao", "不知道"),
    ("juede", "觉得"),
    ("yinwei", "因为"),
    ("suoyi", "所以"),
    ("danshi", "但是"),
    ("ruguo", "如果"),
    ("yijing", "已经"),
    ("haishi", "还是"),
    ("huozhe", "或者"),
    ("ranhou", "然后"),
    ("jiushi", "就是"),
    ("bushi", "不是"),
    ("buhao", "不好"),
    ("henhao", "很好"),
    ("zhende", "真的"),
    ("duibuqi", "对不起"),
    ("meiguanxi", "没关系"),
    ("meiwenti", "没问题"),
    ("yige", "一个"),
    ("jige", "几个"),
    ("duoshao", "多少"),
    ("suoyou", "所有"),
    ("meige", "每个"),
    ("qita", "其他"),
    ("tongyang", "同样"),
    ("butong", "不同"),
    ("xiangtong", "相同"),
    ("zhongyao", "重要"),
    ("jiandan", "简单"),
    ("kunnan", "困难"),
    ("rongyi", "容易"),
    ("fangbian", "方便"),
    ("kuaile", "快乐"),
    ("kaixin", "开心"),
    ("gaoxing", "高兴"),
    ("wenti", "问题"),
    ("gongzuo", "工作"),
    ("xuexi", "学习"),
    ("shenghuo", "生活"),
    ("xuesheng", "学生"),
    ("laoshi", "老师"),
    ("shangdian", "商店"),
    ("canting", "餐厅"),
    ("difang", "地方"),
    ("dongxi", "东西"),
    ("shiqing", "事情"),
    ("kaishi", "开始"),
    ("jieshu", "结束"),
    ("huilai", "回来"),
    ("chuqu", "出去"),
    ("jinlai", "进来"),
    ("yiqi", "一起"),
    ("kankan", "看看"),
    ("tingting", "听听"),
    ("xiangxiang", "想想"),
    ("shuoshuo", "说说"),
    ("zouzou", "走走"),
    ("shishi", "事实"),
    ("shishi", "试试"),
    ("zhongwen", "中文"),
    ("yingwen", "英文"),
    ("pinyin", "拼音"),
    ("hanzi", "汉字"),
    ("yuyan", "语言"),
    ("wenzi", "文字"),
    ("juzi", "句子"),
    ("wenzhang", "文章"),
    ("xinwen", "新闻"),
    ("tianqi", "天气"),
    ("wendu", "温度"),
    ("feiji", "飞机"),
    ("huoche", "火车"),
    ("qiche", "汽车"),
    ("ditu", "地图"),
    ("tupian", "图片"),
    ("zhaopian", "照片"),
    ("xiangji", "相机"),
    ("luyin", "录音"),
    ("shouji", "手机"),
    ("shoujihao", "手机号"),
    ("diannao", "电脑"),
    ("liulanqi", "浏览器"),
    ("wangye", "网页"),
    ("wangzhan", "网站"),
    ("wangluo", "网络"),
    ("shipin", "视频"),
    ("shipin", "食品"),
    ("yinyue", "音乐"),
    ("youxi", "游戏"),
    ("sousuo", "搜索"),
    ("dizhi", "地址"),
    ("mima", "密码"),
    ("zhanghao", "账号"),
    ("denglu", "登录"),
    ("zhuce", "注册"),
    ("yanzhengma", "验证码"),
    ("xiaoxi", "消息"),
    ("tongzhi", "通知"),
    ("tixing", "提醒"),
    ("richeng", "日程"),
    ("naozhong", "闹钟"),
    ("dianchi", "电池"),
    ("chongdian", "充电"),
    ("liangdu", "亮度"),
    ("yinliang", "音量"),
    ("jianpan", "键盘"),
    ("pingmu", "屏幕"),
    ("shuru", "输入"),
    ("shuchu", "输出"),
    ("xianshi", "显示"),
    ("yincang", "隐藏"),
    ("shouqi", "收起"),
    ("zhankai", "展开"),
    ("gundong", "滚动"),
    ("huadong", "滑动"),
    ("dianji", "点击"),
    ("xuanze", "选择"),
    ("queren", "确认"),
    ("queding", "确定"),
    ("quxiao", "取消"),
    ("wancheng", "完成"),
    ("chenggong", "成功"),
    ("shibai", "失败"),
    ("cuowu", "错误"),
    ("jinggao", "警告"),
    ("anquan", "安全"),
    ("xitong", "系统"),
    ("ruanjian", "软件"),
    ("yingyong", "应用"),
    ("wenjian", "文件"),
    ("shezhi", "设置"),
    ("xinxi", "信息"),
    ("shuju", "数据"),
    ("gengxin", "更新"),
    ("banben", "版本"),
    ("xiazai", "下载"),
    ("anzhuang", "安装"),
    ("shanchu", "删除"),
    ("baocun", "保存"),
    ("dakai", "打开"),
    ("guanbi", "关闭"),
    ("fanhui", "返回"),
    ("jixu", "继续"),
    ("tingzhi", "停止"),
    ("bofang", "播放"),
    ("zanting", "暂停"),
    ("yinggai", "应该"),
    ("xuyao", "需要"),
    ("xiangyao", "想要"),
    ("renwei", "认为"),
    ("feichang", "非常"),
    ("tebie", "特别"),
    ("yizhi", "一直"),
    ("yiding", "一定"),
    ("yixie", "一些"),
    ("yiban", "一般"),
    ("yibian", "一边"),
    ("yihui", "一会"),
    ("haiyou", "还有"),
    ("zheme", "这么"),
    ("name", "那么"),
    ("zheyang", "这样"),
    ("nayang", "那样"),
    ("meitian", "每天"),
    ("meinian", "每年"),
    ("yiqian", "以前"),
    ("houlai", "后来"),
    ("xianran", "显然"),
    ("dangran", "当然"),
    ("biran", "必然"),
    ("turan", "突然"),
    ("huran", "忽然"),
    ("guoran", "果然"),
    ("jingran", "竟然"),
    ("faner", "反而"),
    ("erqie", "而且"),
    ("bingqie", "并且"),
    ("huoxu", "或许"),
    ("dagai", "大概"),
    ("shenmeshihou", "什么时候"),
    ("zenmeban", "怎么办"),
    ("zenmele", "怎么了"),
    ("duijie", "对接"),
    ("bijiao", "比较"),
    ("bijia", "比价"),
    ("gengjia", "更加"),
    ("yuefa", "越发"),
    ("yuelaiyue", "越来越"),
    ("zuihao", "最好"),
    ("zuijin", "最近"),
    ("zuizhong", "最终"),
    ("zuihou", "最后"),
    ("shouxian", "首先"),
    ("qici", "其次"),
    ("raner", "然而"),
    ("yinci", "因此"),
    ("yushi", "于是"),
    ("suiran", "虽然"),
    ("jishi", "即使"),
    ("buguan", "不管"),
    ("wulun", "无论"),
    ("zhiyao", "只要"),
    ("zhiqian", "之前"),
    ("zhihou", "之后"),
    ("zhongjian", "中间"),
    ("zhijian", "之间"),
    ("qizhong", "其中"),
    ("lingwai", "另外"),
    ("ciwai", "此外"),
    ("yishang", "以上"),
    ("yixia", "以下"),
    ("yiwai", "以外"),
    ("zuoyou", "左右"),
    ("qianhou", "前后"),
    ("shangxia", "上下"),
    ("neiwai", "内外"),
    ("daxiao", "大小"),
    ("changduan", "长短"),
    ("gaodi", "高低"),
    ("kuaiman", "快慢"),
    ("huijia", "回家"),
    ("chifan", "吃饭"),
    ("heshui", "喝水"),
    ("shuijiao", "睡觉"),
    ("qichuang", "起床"),
    ("shangban", "上班"),
    ("xiaban", "下班"),
    ("fangxue", "放学"),
    ("kaoshi", "考试"),
    ("zuoye", "作业"),
    ("yinhang", "银行"),
    ("chaoshi", "超市"),
    ("gongyuan", "公园"),
    ("fangjian", "房间"),
    ("keting", "客厅"),
    ("chufang", "厨房"),
    ("cesuo", "厕所"),
    ("menkou", "门口"),
    ("loushang", "楼上"),
    ("louxia", "楼下"),
    ("limian", "里面"),
    ("waimian", "外面"),
    ("shangmian", "上面"),
    ("xiamian", "下面"),
    ("qianmian", "前面"),
    ("houmian", "后面"),
    ("zuobian", "左边"),
    ("youbian", "右边"),
    ("pangbian", "旁边"),
    ("fujin", "附近"),
    ("chengshi", "城市"),
    ("nongcun", "农村"),
    ("guojia", "国家"),
    ("shehui", "社会"),
    ("jingji", "经济"),
    ("wenhua", "文化"),
    ("lishi", "历史"),
    ("shuxue", "数学"),
    ("yingyu", "英语"),
    ("hanyu", "汉语"),
    ("putonghua", "普通话"),
    ("mingzi", "名字"),
    ("dianhua", "电话"),
    ("youxiang", "邮箱"),
    ("zhifubao", "支付宝"),
    ("taobao", "淘宝"),
    ("kuaidi", "快递"),
    ("waimai", "外卖"),
    ("dingdan", "订单"),
    ("zhifu", "支付"),
    ("fukuan", "付款"),
    ("tuikuan", "退款"),
    ("youhui", "优惠"),
    ("pianyi", "便宜"),
    ("mianfei", "免费"),
    ("huiyuan", "会员"),
    ("jifen", "积分"),
    ("huodong", "活动"),
    ("xiayu", "下雨"),
    ("xiaxue", "下雪"),
    ("qingtian", "晴天"),
    ("yintian", "阴天"),
    ("duoyun", "多云"),
    ("yifu", "衣服"),
    ("kuzi", "裤子"),
    ("xiezi", "鞋子"),
    ("wazi", "袜子"),
    ("maozi", "帽子"),
    ("yanjing", "眼镜"),
    ("shoubiao", "手表"),
    ("yaoshi", "钥匙"),
    ("qianbao", "钱包"),
    ("zhengjian", "证件"),
    ("shenfenzheng", "身份证"),
    ("huzhao", "护照"),
    ("jiazhao", "驾照"),
    ("ditie", "地铁"),
    ("gongjiao", "公交"),
    ("chuzuche", "出租车"),
    ("zixingche", "自行车"),
    ("diandongche", "电动车"),
    ("motuoche", "摩托车"),
    ("lukou", "路口"),
    ("honglvdeng", "红绿灯"),
    ("duche", "堵车"),
    ("tingche", "停车"),
    ("jiayou", "加油"),
    ("xinhao", "信号"),
    ("liuliang", "流量"),
    ("taocan", "套餐"),
    ("huafei", "话费"),
    ("kuandai", "宽带"),
    ("luyouqi", "路由器"),
    ("gaosu", "告诉"),
    ("shuohua", "说话"),
    ("kanjian", "看见"),
    ("kandao", "看到"),
    ("tingdao", "听到"),
    ("xiangdao", "想到"),
    ("zhaodao", "找到"),
    ("zuodao", "做到"),
    ("maidao", "买到"),
    ("chidao", "迟到"),
    ("zaodao", "早到"),
    ("likai", "离开"),
    ("daoda", "到达"),
    ("chufa", "出发"),
    ("chuxian", "出现"),
    ("faxian", "发现"),
    ("fasheng", "发生"),
    ("kaifa", "开发"),
    ("fabu", "发布"),
    ("fasong", "发送"),
    ("shoudao", "收到"),
    ("dedao", "得到"),
    ("huode", "获得"),
    ("qude", "取得"),
    ("shixian", "实现"),
    ("jiejue", "解决"),
    ("chuli", "处理"),
    ("guanli", "管理"),
    ("fuwu", "服务"),
    ("bangzhu", "帮助"),
    ("zhichi", "支持"),
    ("tongyi", "同意"),
    ("fandui", "反对"),
    ("jujue", "拒绝"),
    ("jieshou", "接受"),
    ("jieshou", "接收"),
    ("jueding", "决定"),
    ("jihua", "计划"),
    ("anpai", "安排"),
    ("zhunbei", "准备"),
    ("huifu", "恢复"),
    ("tianjia", "添加"),
    ("xiugai", "修改"),
    ("bianji", "编辑"),
    ("tuichu", "退出"),
    ("shengji", "升级"),
    ("xiezai", "卸载"),
    ("qidong", "启动"),
    ("guanji", "关机"),
    ("kaiji", "开机"),
    ("chongqi", "重启"),
    ("beifen", "备份"),
    ("huanyuan", "还原"),
    ("suoding", "锁定"),
    ("jiesuo", "解锁"),
    ("shubiao", "鼠标"),
    ("yinxiang", "音箱"),
    ("erji", "耳机"),
    ("shexiangtou", "摄像头"),
    ("xiangce", "相册"),
    ("yinpin", "音频"),
    ("wenjianjia", "文件夹"),
    ("shuangji", "双击"),
    ("tuodong", "拖动"),
    ("fangda", "放大"),
    ("suoxiao", "缩小"),
    ("quanping", "全屏"),
    ("jieping", "截屏"),
    ("luping", "录屏"),
    ("fenxiang", "分享"),
    ("shoucang", "收藏"),
    ("guanzhu", "关注"),
    ("dianzan", "点赞"),
    ("pinglun", "评论"),
    ("zhuanfa", "转发"),
    ("chazhao", "查找"),
    ("liulan", "浏览"),
    ("shuqian", "书签"),
    ("lishijilu", "历史记录"),
    ("huancun", "缓存"),
    ("qingli", "清理"),
    ("kongjian", "空间"),
    ("neicun", "内存"),
    ("yingpan", "硬盘"),
    ("jingyin", "静音"),
    ("zhendong", "震动"),
    ("rili", "日历"),
    ("duanxin", "短信"),
    ("caidan", "菜单"),
    ("anniu", "按钮"),
    ("tubiao", "图标"),
    ("zhuti", "主题"),
    ("bizhi", "壁纸"),
    ("ziti", "字体"),
    ("shiqu", "时区"),
    ("riqi", "日期"),
    ("yuefen", "月份"),
    ("nianfen", "年份"),
    ("mingnian", "明年"),
    ("benyue", "本月"),
    ("shangyue", "上月"),
    ("xiayue", "下月"),
    ("benzhou", "本周"),
    ("shangzhou", "上周"),
    ("xiazhou", "下周"),
    ("zhoumo", "周末"),
    ("jieri", "节日"),
    ("shengri", "生日"),
    ("jiaqi", "假期"),
    ("lvxing", "旅行"),
    ("lvyou", "旅游"),
    ("jiudian", "酒店"),
    ("jipiao", "机票"),
    ("huochepiao", "火车票"),
    ("menpiao", "门票"),
    ("daohang", "导航"),
    ("dingwei", "定位"),
    ("lujing", "路径"),
    ("juli", "距离"),
    ("fangxiang", "方向"),
    ("zuobiao", "坐标"),
    ("gaodu", "高度"),
    ("sudu", "速度"),
    ("shidu", "湿度"),
    ("kongqi", "空气"),
    ("huanjing", "环境"),
    ("jiankang", "健康"),
    ("yundong", "运动"),
    ("jianshen", "健身"),
    ("paobu", "跑步"),
    ("lanqiu", "篮球"),
    ("zuqiu", "足球"),
    ("pingpang", "乒乓"),
    ("yumaoqiu", "羽毛球"),
    ("gequ", "歌曲"),
    ("geshou", "歌手"),
    ("dianying", "电影"),
    ("dianshiju", "电视剧"),
    ("zongyi", "综艺"),
    ("dongman", "动漫"),
    ("xiaoshuo", "小说"),
    ("manhua", "漫画"),
    ("zhibo", "直播"),
    ("kuaijin", "快进"),
    ("kuaitui", "快退"),
    ("xunhuan", "循环"),
    ("suiji", "随机"),
    ("gedan", "歌单"),
    ("shuji", "书籍"),
    ("kecheng", "课程"),
    ("chengji", "成绩"),
    ("fenshu", "分数"),
    ("daan", "答案"),
    ("timu", "题目"),
    ("huida", "回答"),
    ("tiwen", "提问"),
    ("jiangjie", "讲解"),
    ("fuxi", "复习"),
    ("yuxi", "预习"),
    ("ketang", "课堂"),
    ("jiaoshi", "教室"),
    ("shitang", "食堂"),
    ("tushuguan", "图书馆"),
    ("shiyan", "实验"),
    ("yanjiu", "研究"),
    ("lunwen", "论文"),
    ("baogao", "报告"),
    ("zongjie", "总结"),
    ("mubiao", "目标"),
    ("renwu", "任务"),
    ("xiangmu", "项目"),
    ("tuandui", "团队"),
    ("tongshi", "同事"),
    ("lingdao", "领导"),
    ("laoban", "老板"),
    ("yuangong", "员工"),
    ("kehu", "客户"),
    ("yonghu", "用户"),
    ("huiyi", "会议"),
    ("mianshi", "面试"),
    ("jianli", "简历"),
    ("gongzi", "工资"),
    ("jiangjin", "奖金"),
    ("fuze", "负责"),
    ("lianxi", "联系"),
    ("goutong", "沟通"),
    ("xiezuo", "协作"),
    ("hezuo", "合作"),
    ("jingzheng", "竞争"),
    ("shichang", "市场"),
    ("chanpin", "产品"),
    ("jiage", "价格"),
    ("xiaoshou", "销售"),
    ("yingxiao", "营销"),
    ("guanggao", "广告"),
    ("pinpai", "品牌"),
    ("gongsi", "公司"),
    ("qiye", "企业"),
    ("hangye", "行业"),
    ("yingjian", "硬件"),
    ("fuwuqi", "服务器"),
    ("shujuku", "数据库"),
    ("chengxu", "程序"),
    ("daima", "代码"),
    ("ceshi", "测试"),
    ("diaoshi", "调试"),
    ("guzhang", "故障"),
    ("baoyang", "保养"),
    ("jiancha", "检查"),
    ("weihu", "维护"),
    ("baozhang", "保障"),
    ("fengxian", "风险"),
    ("tishi", "提示"),
    ("shuoming", "说明"),
    ("jiaocheng", "教程"),
    ("zhinan", "指南"),
    ("shouce", "手册"),
    ("guifan", "规范"),
    ("biaozhun", "标准"),
    ("yaoqiu", "要求"),
    ("tiaojian", "条件"),
    ("xianzhi", "限制"),
    ("quanxian", "权限"),
    ("yanzheng", "验证"),
    ("yinsi", "隐私"),
    ("baomi", "保密"),
    ("shouquan", "授权"),
    ("xuke", "许可"),
    ("xieyi", "协议"),
    ("tiaokuan", "条款"),
    ("banquan", "版权"),
    ("zhuanli", "专利"),
    ("shangbiao", "商标"),
    ("zhengshu", "证书"),
    ("taoyan", "讨厌"),
    ("haipa", "害怕"),
    ("danxin", "担心"),
    ("fangxin", "放心"),
    ("shangxin", "伤心"),
    ("shengqi", "生气"),
    ("xingfu", "幸福"),
    ("tongku", "痛苦"),
    ("pibei", "疲惫"),
    ("leile", "累了"),
    ("kunle", "困了"),
    ("ele", "饿了"),
    ("kele", "渴了"),
    ("bingle", "病了"),
    ("haole", "好了"),
    ("wanle", "完了"),
    ("suanle", "算了"),
    ("biele", "别了"),
    ("zoule", "走了"),
    ("laile", "来了"),
    ("qule", "去了"),
    ("daole", "到了"),
    ("kanwan", "看完"),
    ("chiwan", "吃完"),
    ("zuowan", "做完"),
    ("xiewan", "写完"),
    ("shuowan", "说完"),
    ("tingwan", "听完"),
    ("maiwan", "买完"),
    ("xuehui", "学会"),
    ("nongdong", "弄懂"),
    ("gaoding", "搞定"),
    ("meishi", "没事"),
    ("meicuo", "没错"),
    ("duile", "对了"),
    ("jiade", "假的"),
    ("haode", "好的"),
    ("buxing", "不行"),
    ("taihao", "太好"),
    ("bucuo", "不错"),
    ("haixing", "还行"),
    ("chabuduo", "差不多"),
    ("buyao", "不要"),
    ("bixu", "必须"),
    ("kending", "肯定"),
    ("mingbai", "明白"),
    ("qingchu", "清楚"),
    ("hutu", "糊涂"),
    ("mafan", "麻烦"),
    ("fuza", "复杂"),
    ("guanjian", "关键"),
    ("teshu", "特殊"),
    ("putong", "普通"),
    ("zhengchang", "正常"),
    ("yichang", "异常"),
    ("zhengque", "正确"),
    ("heli", "合理"),
    ("hefa", "合法"),
    ("youxiao", "有效"),
    ("wuxiao", "无效"),
    ("meiyong", "没用"),
    ("haoyong", "好用"),
    ("nanyong", "难用"),
    ("nankan", "难看"),
    ("nanting", "难听"),
    ("nanchi", "难吃"),
    ("haowan", "好玩"),
    ("wuliao", "无聊"),
    ("youqu", "有趣"),
    ("meiyisi", "没意思"),
    ("youyisi", "有意思"),
    ("lihai", "厉害"),
    ("congming", "聪明"),
    ("bendan", "笨蛋"),
    ("keai", "可爱"),
    ("piaoliang", "漂亮"),
    ("shuaiqi", "帅气"),
    ("wenrou", "温柔"),
    ("reqing", "热情"),
    ("lengmo", "冷漠"),
    ("naixin", "耐心"),
    ("xixin", "细心"),
    ("cuxin", "粗心"),
    ("renzhen", "认真"),
    ("mahu", "马虎"),
    ("nuli", "努力"),
    ("landuo", "懒惰"),
    ("qinfen", "勤奋"),
    ("yonggan", "勇敢"),
    ("danxiao", "胆小"),
    ("zixin", "自信"),
    ("zibei", "自卑"),
    ("qianxu", "谦虚"),
    ("jiaoao", "骄傲"),
    ("chengshi", "诚实"),
    ("shanliang", "善良"),
    ("xiee", "邪恶"),
    ("zhengyi", "正义"),
    ("gongping", "公平"),
    ("gongzheng", "公正"),
    ("ziyou", "自由"),
    ("minzhu", "民主"),
    ("fazhi", "法治"),
    ("wenming", "文明"),
    ("hexie", "和谐"),
    ("youshan", "友善"),
    ("jingye", "敬业"),
    ("chengxin", "诚信"),
    ("aiguo", "爱国"),
    ("fuqiang", "富强"),
    // Words whose greedy longest-prefix split is wrong (`ken`+`eng`,
    // `qun`+tail, `nang`+tail): segment() follows the word instead.
    ("keneng", "可能"),
    ("kenengxing", "可能性"),
    ("yinei", "以内"),
    ("qunian", "去年"),
    ("nanguo", "难过"),
    ("sushe", "宿舍"),
];

/// The phrase for joined syllable pinyin `key` (`nihao`), from the
/// phrase table, or `None` when the table has no word for it.
pub fn phrase_for(key: &str) -> Option<&'static str> {
    PHRASE_TABLE
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, phrase)| *phrase)
}

/// Every word for joined syllable pinyin `key`, in rank order.
pub fn words_for(key: &str) -> impl Iterator<Item = &'static str> + '_ {
    PHRASE_TABLE
        .iter()
        .filter(move |(k, _)| *k == key)
        .map(|(_, word)| *word)
}

/// One candidate on the bar: the text it puts in, how many bytes of
/// the buffer picking it takes away, and whether it is a whole word
/// (drawn as the accent chip) rather than one character of the first
/// syllable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub text: String,
    pub consume: usize,
    pub word: bool,
}

impl Pinyin {
    pub fn new() -> Self {
        Self::default()
    }

    /// The candidates for the buffer's first syllable, in order, or
    /// empty while no whole syllable is there yet.
    pub fn candidates(&self) -> &'static str {
        self.first().map(|(chars, _)| chars).unwrap_or("")
    }

    /// The buffer's first syllable and how much of the buffer it
    /// takes: the first syllable of [`segment`], so the single
    /// characters on offer agree with the split the bar shows
    /// (`keneng` offers `ke`'s 可, not `ken`'s 肯).
    pub fn first(&self) -> Option<(&'static str, usize)> {
        let (syllables, _) = self.segments();
        let syllable = syllables.first()?;
        Some((lookup(syllable)?, syllable.len()))
    }

    /// The buffer's whole syllables and its unsegmented tail.
    pub fn segments(&self) -> (Vec<&str>, &str) {
        segment(&self.buffer)
    }

    /// The whole phrase the buffer offers as one chip: the segmented
    /// prefix of two or more syllables — from the phrase table when it
    /// has the phrase, else the first candidate of each syllable in
    /// order. `None` while fewer than two syllables are whole, so a
    /// single syllable never offers itself as a phrase.
    pub fn phrase(&self) -> Option<String> {
        let (syllables, _) = self.segments();
        if syllables.len() < 2 {
            return None;
        }
        let key = syllables.concat();
        if let Some(phrase) = phrase_for(&key) {
            return Some(phrase.to_string());
        }
        let mut out = String::new();
        for syllable in &syllables {
            out.push(lookup(syllable)?.chars().next()?);
        }
        Some(out)
    }

    /// How many letters of the buffer the phrase takes: the segmented
    /// prefix, in bytes.
    pub fn phrase_len(&self) -> usize {
        let (syllables, _) = self.segments();
        syllables.iter().map(|syllable| syllable.len()).sum()
    }

    /// The bar's candidates, ranked, at most [`CANDIDATES_SHOWN`]:
    ///
    /// 1. whole words for two or more whole syllables — every table
    ///    word for the joined key, else the phrase the first
    ///    candidate of each syllable composes;
    /// 2. completions: table words whose key the buffer is the
    ///    start of, once more than the first syllable is typed
    ///    (`niha` and `zhongg` offer 你好 and 中国), shortest key
    ///    first, then table order;
    /// 3. table words for a whole-syllable prefix of the buffer
    ///    (`nihaoma` still offers 你好), longest prefix first;
    /// 4. the first syllable's own characters, common first in the
    ///    dictionary's frequency order — for a single syllable these
    ///    are the whole list.
    ///
    /// No text is offered twice. Empty while no whole syllable is
    /// there yet.
    pub fn candidate_list(&self) -> Vec<Candidate> {
        let (syllables, _) = self.segments();
        let Some((chars, first_len)) = self.first() else {
            return Vec::new();
        };
        let mut out: Vec<Candidate> = Vec::new();
        let push = |out: &mut Vec<Candidate>, text: &str, consume: usize, word: bool| {
            if out.len() < CANDIDATES_SHOWN && !out.iter().any(|c| c.text == text) {
                out.push(Candidate {
                    text: text.to_string(),
                    consume,
                    word,
                });
            }
        };
        let mut exact = false;
        if syllables.len() >= 2 {
            let key = syllables.concat();
            for word in words_for(&key) {
                exact = true;
                push(&mut out, word, key.len(), true);
            }
        }
        if self.buffer.len() > first_len {
            // Completions in table rank order — the table is
            // most-used first, so a part-typed key offers the words
            // people mean, not the shortest keys — and at most
            // three, so they never crowd out the composed phrase
            // and the characters.
            let mut offered = 0;
            for (key, word) in PHRASE_TABLE
                .iter()
                .filter(|(key, _)| key.len() > self.buffer.len() && key.starts_with(&self.buffer))
            {
                if offered >= 3 {
                    break;
                }
                let before = out.len();
                push(&mut out, word, self.buffer.len(), true);
                if out.len() > before {
                    offered += 1;
                }
            }
        }
        if syllables.len() >= 2 {
            // The composed phrase only where no table word matched:
            // a completion (`niha` -> 你好) outranks composing the
            // syllables as typed (`ni` + `ha` -> 你哈).
            if !exact {
                if let Some(phrase) = self.phrase() {
                    push(&mut out, &phrase, self.phrase_len(), true);
                }
            }
            for take in (2..syllables.len()).rev() {
                let prefix: String = syllables[..take].concat();
                for word in words_for(&prefix) {
                    push(&mut out, word, prefix.len(), true);
                }
            }
        }
        if syllables.len() == 1 && self.buffer.len() == first_len {
            // One syllable still offers its common words — hao is
            // 好吃 and 好看 as well as 好 — after the first few
            // characters, so the characters are never buried.
            for ch in chars.chars().take(3) {
                push(&mut out, &ch.to_string(), first_len, false);
            }
            let mut offered = 0;
            for (key, word) in PHRASE_TABLE
                .iter()
                .filter(|(key, _)| key.len() >= self.buffer.len() && key.starts_with(&self.buffer))
            {
                if offered >= 3 {
                    break;
                }
                let before = out.len();
                push(&mut out, word, self.buffer.len(), true);
                if out.len() > before {
                    offered += 1;
                }
            }
        }
        for ch in chars.chars() {
            if out.len() >= CANDIDATES_SHOWN {
                break;
            }
            push(&mut out, &ch.to_string(), first_len, false);
        }
        out
    }

    /// Pick candidate `at` from [`Pinyin::candidate_list`]: its text
    /// goes out and the buffer bytes it stands for leave, the rest
    /// staying for the next syllable. `None` past the list's end.
    pub fn take_candidate_at(&mut self, at: usize) -> Option<String> {
        let candidate = self.candidate_list().into_iter().nth(at)?;
        self.buffer
            .drain(..candidate.consume.min(self.buffer.len()));
        self.scroll = 0;
        Some(candidate.text)
    }

    /// Commit the phrase: it goes out and its syllables leave the
    /// buffer, the tail staying for the next syllable. The bar's swipe
    /// resets with it, as with every change to the buffer.
    pub fn take_phrase(&mut self) -> Option<String> {
        let phrase = self.phrase()?;
        let len = self.phrase_len();
        self.buffer.drain(..len);
        self.scroll = 0;
        Some(phrase)
    }

    /// The buffer as the bar shows it: its syllables split with `·`,
    /// so the user sees how it segmented (`ni·hao`, `ni·ha` while the
    /// second syllable is still coming).
    pub fn display_buffer(&self) -> String {
        let (syllables, tail) = self.segments();
        let mut parts: Vec<&str> = syllables;
        if !tail.is_empty() {
            parts.push(tail);
        }
        parts.join("·")
    }

    /// Commit the buffer's first syllable's candidate `ch`: the character
    /// goes in and the syllable leaves the buffer. Returns the character.
    pub fn take_candidate(&mut self, ch: char) -> char {
        if let Some((_, len)) = self.first() {
            self.buffer.drain(..len);
        }
        self.scroll = 0;
        ch
    }

    /// Commit the buffer's first syllable's first candidate, if there is
    /// one. Returns the character committed.
    pub fn take_first(&mut self) -> Option<char> {
        let first = self.candidates().chars().next()?;
        Some(self.take_candidate(first))
    }

    /// Commit the whole buffer as the Latin letters it is.
    pub fn take_raw(&mut self) -> String {
        self.scroll = 0;
        std::mem::take(&mut self.buffer)
    }

    /// Clear the buffer without committing it.
    pub fn clear(&mut self) {
        self.buffer.clear();
        self.scroll = 0;
    }
}

/// What a keyboard key does while pinyin mode is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PinyinKey {
    /// The key went to the pinyin buffer; nothing goes in yet.
    Buffered,
    /// Put this text in at the cursor, then carry on as usual.
    Insert(String),
    /// The key is not a pinyin key: handle it as usual.
    Pass,
}

/// A keyboard key while pinyin mode is on. Letters go to the buffer;
/// Space takes the whole phrase when two or more syllables are whole,
/// else the first candidate; Backspace takes back a buffer letter
/// first; Enter commits the buffer as its Latin letters; a digit or
/// symbol commits the first candidate and then the key itself is
/// handled as usual.
pub fn pinyin_key(py: &mut Pinyin, cap: Cap, layer: Layer) -> PinyinKey {
    match cap {
        Cap::Char(ch) if layer == Layer::Letters || layer == Layer::Shifted => {
            if ch.is_ascii_lowercase() {
                py.buffer.push(ch);
                py.scroll = 0;
                PinyinKey::Buffered
            } else {
                // A capital or other letter while shifted: the buffer
                // takes it in lower case, as a pinyin letter.
                py.buffer.push(ch.to_ascii_lowercase());
                py.scroll = 0;
                PinyinKey::Buffered
            }
        }
        Cap::Char(_) => {
            // A digit or symbol: commit what the buffer holds, then let
            // the key itself go in as usual.
            match py.take_first() {
                Some(ch) => PinyinKey::Insert(ch.to_string()),
                None => {
                    let raw = py.take_raw();
                    if raw.is_empty() {
                        PinyinKey::Pass
                    } else {
                        PinyinKey::Insert(raw)
                    }
                }
            }
        }
        Cap::Space => match py.take_phrase() {
            Some(phrase) => PinyinKey::Insert(phrase),
            None => match py.take_first() {
                Some(ch) => PinyinKey::Insert(ch.to_string()),
                None => {
                    // No candidate yet: the buffer is not a syllable. Keep
                    // it and put a space in, so the letters are not lost.
                    if py.buffer.is_empty() {
                        PinyinKey::Pass
                    } else {
                        let raw = py.take_raw();
                        PinyinKey::Insert(format!("{raw} "))
                    }
                }
            },
        },
        Cap::Backspace => {
            if py.buffer.pop().is_some() {
                py.scroll = 0;
                PinyinKey::Buffered
            } else {
                PinyinKey::Pass
            }
        }
        Cap::Enter => {
            if py.buffer.is_empty() {
                PinyinKey::Pass
            } else {
                let raw = py.take_raw();
                PinyinKey::Insert(raw)
            }
        }
        Cap::Shift | Cap::Show(_) => {
            // Leaving the letters commits the first candidate, so the
            // buffer is not left hanging on another layer.
            match py.take_first() {
                Some(ch) => PinyinKey::Insert(ch.to_string()),
                None => PinyinKey::Pass,
            }
        }
        Cap::Lang | Cap::Hide => {
            // The language key itself decides what the buffer becomes
            // (the toggle inserts the raw letters and turns pinyin
            // off), and the hide key puts the keyboard away with the
            // buffer kept for when it comes back.
            PinyinKey::Pass
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_syllables_offer_the_common_character_first() {
        assert_eq!(lookup("ni").unwrap().chars().next(), Some('你'));
        assert_eq!(lookup("hao").unwrap().chars().next(), Some('好'));
        assert_eq!(lookup("wo").unwrap().chars().next(), Some('我'));
        assert_eq!(lookup("shi").unwrap().chars().next(), Some('是'));
        assert_eq!(lookup("zhong").unwrap().chars().next(), Some('中'));
        assert_eq!(lookup("guo").unwrap().chars().next(), Some('国'));
        assert!(lookup("xyzzy").is_none());
    }

    #[test]
    fn first_ten_candidates_are_common_characters() {
        // The dictionary is ordered by corpus frequency, so the first
        // candidates a user sees are the characters they actually use.
        // Before the re-sort these started with rare characters (`ai`
        // opened with 乂, `an` buried 安 at 16th, `ni` showed 伱伲).
        let first8 = |syl: &str| lookup(syl).unwrap().chars().take(8).collect::<String>();
        let first10 = |syl: &str| lookup(syl).unwrap().chars().take(10).collect::<String>();
        assert_eq!(first10("ni"), "你呢尼泥拟逆妮腻倪匿");
        assert_eq!(first10("hao"), "好号浩耗豪毫嚎皓昊郝");
        // The head of each syllable is curated per reading: the
        // generated global-frequency order put polyphonic characters
        // here (`ai` 爱奇碍乃呆, `zhe` 这着者著折哲斥遮浙堵,
        // `shi` …使什提式, `kan` 看喊, `zhong` …终童钟,
        // `guo` 国过活果划, `an` 干安广按厂).
        assert_eq!(first10("ai"), "爱哎唉挨矮哀艾癌隘蔼");
        assert_eq!(first10("zhe"), "这着者著折遮哲蔗浙辙");
        assert_eq!(first10("shi"), "是时事实十使式试视市");
        assert_eq!(first8("kan"), "看砍刊堪坎嵌阚勘");
        assert_eq!(first8("zhong"), "中种重众终钟忠肿");
        assert_eq!(first8("guo"), "国过果锅郭裹蝈帼");
        assert_eq!(first8("an"), "安按案暗岸俺鞍氨");
        assert_eq!(first8("yi"), "一以已意义亿易医");
        assert_eq!(first8("ge"), "个各歌格哥隔葛革");
        assert_eq!(first8("ji"), "几机记级极计技际");
        assert_eq!(first8("jian"), "见间建健剑键检简");
        assert_eq!(first8("wei"), "为位未味围维委危");
        assert_eq!(first8("xie"), "谢写鞋些协血解接");
        assert_eq!(first8("ma"), "吗马妈麻嘛码骂抹");
        // The bar offers twenty candidates at once, in a single row
        // that swipes sideways.
        assert_eq!(CANDIDATES_SHOWN, 20);
    }

    #[test]
    fn common_words_and_characters_come_first() {
        let first = |buffer: &str| {
            let mut py = Pinyin::new();
            py.buffer = buffer.to_string();
            py.candidate_list()[0].text.clone()
        };
        for (buffer, word) in [
            ("woshi", "我是"), ("haoma", "好吗"), ("dianshi", "电视"),
            ("yisheng", "医生"), ("gege", "哥哥"), ("jiejie", "姐姐"),
            ("zhuyi", "注意"), ("sange", "三个"), ("fangan", "方案"),
            ("shuaji", "刷机"), ("beijing", "北京"), ("xian", "西安"),
            ("hunan", "湖南"), ("deshihou", "的时候"), ("ng", "嗯"),
            ("jv", "句"), ("wa", "哇"), ("gen", "跟"), ("er", "而"),
        ] {
            assert_eq!(first(buffer), word, "{buffer}");
        }
        // Completions follow table rank, not key length.
        assert_eq!(first("shij"), "时间");
        assert_eq!(first("jinni"), "今年");
        assert_eq!(first("yih"), "以后");
    }

    #[test]
    fn first_syllable_is_the_longest_prefix() {
        // `nihao` is `ni` + `hao`, not `nih` + `ao`.
        let (chars, len) = first_syllable("nihao").unwrap();
        assert_eq!(chars.chars().next(), Some('你'));
        assert_eq!(len, 2);
        // `zhong` is one syllable, not `zho` + `ng`.
        let (chars, len) = first_syllable("zhong").unwrap();
        assert_eq!(chars.chars().next(), Some('中'));
        assert_eq!(len, 5);
        // A lone `n` is the hum, as people type it.
        assert_eq!(first_syllable("n").map(|(c, _)| c), Some("嗯"));
        assert!(first_syllable("").is_none());
    }

    #[test]
    fn typing_nihao_offers_ni_then_hao() {
        let mut py = Pinyin::new();
        py.enabled = true;
        for ch in "nihao".chars() {
            assert_eq!(
                pinyin_key(&mut py, Cap::Char(ch), Layer::Letters),
                PinyinKey::Buffered
            );
        }
        assert_eq!(py.buffer, "nihao");
        assert_eq!(py.candidates().chars().next(), Some('你'));
        // Picking one character at a time still works: taking 你 leaves
        // `hao` in the buffer, offering 好.
        assert_eq!(py.take_candidate('你'), '你');
        assert_eq!(py.buffer, "hao");
        assert_eq!(py.candidates().chars().next(), Some('好'));
        // Taking 好 leaves an empty buffer.
        assert_eq!(py.take_candidate('好'), '好');
        assert!(py.buffer.is_empty());
    }

    #[test]
    fn space_commits_the_whole_phrase() {
        let mut py = Pinyin::new();
        py.enabled = true;
        for ch in "nihao".chars() {
            assert_eq!(
                pinyin_key(&mut py, Cap::Char(ch), Layer::Letters),
                PinyinKey::Buffered
            );
        }
        // Space takes the whole phrase at once, not one syllable.
        assert_eq!(
            pinyin_key(&mut py, Cap::Space, Layer::Letters),
            PinyinKey::Insert("你好".to_string())
        );
        assert!(py.buffer.is_empty());
        // A single syllable is unchanged: Space takes its first
        // candidate, as before.
        for ch in "ni".chars() {
            assert_eq!(
                pinyin_key(&mut py, Cap::Char(ch), Layer::Letters),
                PinyinKey::Buffered
            );
        }
        assert_eq!(
            pinyin_key(&mut py, Cap::Space, Layer::Letters),
            PinyinKey::Insert("你".to_string())
        );
        assert!(py.buffer.is_empty());
        // A trailing partial syllable stays: `nih` commits 你 and
        // keeps `h` (`ha` would be a whole syllable of its own).
        for ch in "nih".chars() {
            assert_eq!(
                pinyin_key(&mut py, Cap::Char(ch), Layer::Letters),
                PinyinKey::Buffered
            );
        }
        assert_eq!(
            pinyin_key(&mut py, Cap::Space, Layer::Letters),
            PinyinKey::Insert("你".to_string())
        );
        assert_eq!(py.buffer, "h");
    }

    #[test]
    fn segment_splits_the_whole_buffer() {
        assert_eq!(segment("nihao"), (vec!["ni", "hao"], ""));
        // `ha` is a syllable of its own (哈), so `niha` is two whole
        // syllables; a lone `h` is the tail.
        assert_eq!(segment("niha"), (vec!["ni", "ha"], ""));
        assert_eq!(segment("nih"), (vec!["ni"], "h"));
        assert_eq!(segment("zhongguo"), (vec!["zhong", "guo"], ""));
        // Greedy longest-prefix cuts these wrong (`ken` + `eng`,
        // `qun` + tail `ian`, `nang` + tail `uo`); the split follows
        // the phrase-table word / backtracks to a whole cover.
        assert_eq!(segment("keneng"), (vec!["ke", "neng"], ""));
        assert_eq!(segment("qunian"), (vec!["qu", "nian"], ""));
        assert_eq!(segment("nanguo"), (vec!["nan", "guo"], ""));
        assert_eq!(segment("yinei"), (vec!["yi", "nei"], ""));
        // A table word's own split wins: `xian` is 西安, xi + an.
        assert_eq!(segment("xian"), (vec!["xi", "an"], ""));
        assert_eq!(segment("xyzzy"), (Vec::<&str>::new(), "xyzzy"));
        assert_eq!(segment(""), (Vec::<&str>::new(), ""));
        // A tail after whole syllables stays unsegmented.
        assert_eq!(segment("nihaox"), (vec!["ni", "hao"], "x"));
    }

    #[test]
    fn phrase_composes_first_candidates_or_the_table_word() {
        let phrase = |buffer: &str| {
            let mut py = Pinyin::new();
            py.buffer = buffer.to_string();
            py.phrase()
        };
        assert_eq!(phrase("nihao"), Some("你好".to_string()));
        assert_eq!(phrase("zhongguo"), Some("中国".to_string()));
        assert_eq!(phrase("xiexie"), Some("谢谢".to_string()));
        // The table overrides where composition comes out wrong: the
        // first candidate of `shi` is 是, so `shihou` would compose
        // to 是候 without it.
        assert_eq!(phrase("shihou"), Some("时候".to_string()));
        assert_eq!(phrase("difang"), Some("地方".to_string()));
        assert_eq!(phrase("xianzai"), Some("现在".to_string()));
        assert_eq!(phrase("jintian"), Some("今天".to_string()));
        // Fewer than two whole syllables offer no phrase.
        assert_eq!(phrase("ni"), None);
        assert_eq!(phrase("nih"), None);
        assert_eq!(phrase(""), None);
        // A tail after whole syllables still offers the phrase for the
        // whole part.
        assert_eq!(phrase("nihaox"), Some("你好".to_string()));
    }

    #[test]
    fn every_phrase_table_entry_segments_and_matches() {
        // Each table key must split into whole syllables, and the
        // phrase it offers must be the table's word — a key that does
        // not segment would never be offered at all.
        for (key, word) in PHRASE_TABLE {
            let (syllables, tail) = segment(key);
            assert!(syllables.len() >= 2, "{key} segments to {syllables:?}");
            assert_eq!(tail, "", "{key} leaves tail {tail:?}");
            let mut py = Pinyin::new();
            py.buffer = key.to_string();
            // The first word for a key is its phrase; later homophones
            // follow it on the bar.
            assert_eq!(py.phrase().as_deref(), phrase_for(key), "{key}");
            assert!(
                py.candidate_list()
                    .iter()
                    .any(|c| c.text == *word && c.word),
                "{key} offers {word}"
            );
        }
    }

    #[test]
    fn take_phrase_commits_the_segmented_prefix_only() {
        let mut py = Pinyin::new();
        py.buffer = "nihaox".to_string();
        assert_eq!(py.take_phrase(), Some("你好".to_string()));
        assert_eq!(py.buffer, "x");
        let mut py = Pinyin::new();
        py.buffer = "ni".to_string();
        assert_eq!(py.take_phrase(), None);
        assert_eq!(py.buffer, "ni");
    }

    #[test]
    fn display_buffer_shows_the_syllable_split() {
        let shown = |buffer: &str| {
            let mut py = Pinyin::new();
            py.buffer = buffer.to_string();
            py.display_buffer()
        };
        assert_eq!(shown("nihao"), "ni·hao");
        assert_eq!(shown("niha"), "ni·ha");
        assert_eq!(shown("ni"), "ni");
        assert_eq!(shown("xyz"), "xyz");
        assert_eq!(shown(""), "");
        assert_eq!(shown("zhongguo"), "zhong·guo");
    }

    #[test]
    fn backspace_takes_back_buffer_letters_first() {
        let mut py = Pinyin::new();
        py.enabled = true;
        for ch in "nih".chars() {
            assert_eq!(
                pinyin_key(&mut py, Cap::Char(ch), Layer::Letters),
                PinyinKey::Buffered
            );
        }
        assert_eq!(
            pinyin_key(&mut py, Cap::Backspace, Layer::Letters),
            PinyinKey::Buffered
        );
        assert_eq!(py.buffer, "ni");
        assert_eq!(
            pinyin_key(&mut py, Cap::Backspace, Layer::Letters),
            PinyinKey::Buffered
        );
        assert_eq!(
            pinyin_key(&mut py, Cap::Backspace, Layer::Letters),
            PinyinKey::Buffered
        );
        assert!(py.buffer.is_empty());
        // With an empty buffer, backspace passes through to the text.
        assert_eq!(
            pinyin_key(&mut py, Cap::Backspace, Layer::Letters),
            PinyinKey::Pass
        );
    }

    #[test]
    fn enter_commits_the_buffer_as_latin() {
        let mut py = Pinyin::new();
        py.enabled = true;
        for ch in "abc".chars() {
            assert_eq!(
                pinyin_key(&mut py, Cap::Char(ch), Layer::Letters),
                PinyinKey::Buffered
            );
        }
        // `abc` is no syllable, so Enter gives back the letters.
        assert_eq!(
            pinyin_key(&mut py, Cap::Enter, Layer::Letters),
            PinyinKey::Insert("abc".to_string())
        );
        assert!(py.buffer.is_empty());
        assert_eq!(
            pinyin_key(&mut py, Cap::Enter, Layer::Letters),
            PinyinKey::Pass
        );
    }

    #[test]
    fn candidate_list_ranks_words_first_then_common_characters() {
        let list = |buffer: &str| {
            let mut py = Pinyin::new();
            py.buffer = buffer.to_string();
            py.candidate_list()
        };
        let texts = |buffer: &str| {
            list(buffer)
                .iter()
                .map(|c| c.text.clone())
                .collect::<Vec<_>>()
        };
        // Two syllables: the word first, then the first syllable's
        // characters in frequency order, twenty in all.
        let nihao = list("nihao");
        assert_eq!(nihao.len(), CANDIDATES_SHOWN);
        assert_eq!(nihao[0].text, "你好");
        assert!(nihao[0].word && nihao[0].consume == 5);
        assert_eq!(&texts("nihao")[1..4], ["你", "呢", "尼"]);
        // Homophone words share a key in rank order, before singles.
        assert_eq!(&texts("tamen")[..3], ["他们", "她们", "它们"]);
        assert_eq!(&texts("shijian")[..3], ["时间", "事件", "实践"]);
        assert_eq!(&texts("shipin")[..2], ["视频", "食品"]);
        // The words ovo named, each first for its pinyin.
        for (key, word) in [
            ("women", "我们"),
            ("keyi", "可以"),
            ("meiyou", "没有"),
            ("shenme", "什么"),
            ("zenme", "怎么"),
            ("zhege", "这个"),
            ("nage", "哪个"),
            ("xianzai", "现在"),
            ("jintian", "今天"),
            ("mingtian", "明天"),
            ("xihuan", "喜欢"),
            ("zhidao", "知道"),
            ("juede", "觉得"),
            ("yinwei", "因为"),
            ("suoyi", "所以"),
            ("danshi", "但是"),
            ("ruguo", "如果"),
            ("yijing", "已经"),
            ("haishi", "还是"),
            ("huozhe", "或者"),
            ("ranhou", "然后"),
            ("shihou", "时候"),
            ("wenti", "问题"),
            ("gongzuo", "工作"),
            ("xuexi", "学习"),
            ("shenghuo", "生活"),
            ("shouji", "手机"),
            ("diannao", "电脑"),
            ("liulanqi", "浏览器"),
            ("yinyue", "音乐"),
            ("youxi", "游戏"),
            ("tianqi", "天气"),
            ("difang", "地方"),
            ("dongxi", "东西"),
            ("shiqing", "事情"),
            ("kaishi", "开始"),
            ("jieshu", "结束"),
            ("huilai", "回来"),
            ("chuqu", "出去"),
            ("jinlai", "进来"),
            ("kankan", "看看"),
            ("tingting", "听听"),
            ("xiangxiang", "想想"),
            ("shuoshuo", "说说"),
            ("zouzou", "走走"),
        ] {
            assert_eq!(texts(key)[0], word, "{key}");
        }
        // A single syllable: common characters first, its common
        // words after the first few, still twenty in all.
        let hao = list("hao");
        assert_eq!(hao.len(), CANDIDATES_SHOWN);
        assert_eq!(&texts("hao")[..6], ["好", "号", "浩", "好吗", "好吃", "好看"]);
        // Part-typed second syllable completes to the word.
        assert_eq!(texts("niha")[0], "你好");
        assert_eq!(texts("zhongg")[0], "中国");
        assert_eq!(list("zhongg")[0].consume, 6);
        // A whole word that is also a prefix of a longer one offers
        // both, exact first.
        assert_eq!(&texts("shouji")[..2], ["手机", "手机号"]);
        // A prefix word survives a further syllable, consuming only
        // its own letters.
        let nihaoma = list("nihaoma");
        assert_eq!(nihaoma[1].text, "你好");
        assert_eq!(nihaoma[1].consume, 5);
        // No syllable yet, no candidates; nothing offered twice.
        assert_eq!(texts("n")[0], "嗯");
        let mut seen = std::collections::HashSet::new();
        assert!(texts("shijian").iter().all(|t| seen.insert(t.clone())));
    }

    #[test]
    fn top_candidate_is_the_common_word_or_character() {
        let top = |buffer: &str| {
            let mut py = Pinyin::new();
            py.buffer = buffer.to_string();
            py.candidate_list()
                .first()
                .map(|c| c.text.clone())
                .unwrap_or_default()
        };
        // Single syllables: the most common character first.
        for (key, word) in [
            ("de", "的"),
            ("shi", "是"),
            ("wo", "我"),
            ("ni", "你"),
            ("hao", "好"),
            ("ta", "他"),
            ("men", "们"),
            ("ma", "吗"),
            ("an", "安"),
            ("ai", "爱"),
            ("yi", "一"),
            ("ge", "个"),
            ("ren", "人"),
            ("da", "大"),
            ("lai", "来"),
            ("shang", "上"),
            ("xia", "下"),
            ("zhe", "这"),
            ("na", "那"),
            ("zai", "在"),
            ("you", "有"),
            ("he", "和"),
            ("bu", "不"),
            ("le", "了"),
            ("en", "嗯"),
            ("lue", "略"),
            ("nue", "虐"),
        ] {
            assert_eq!(top(key), word, "{key}");
        }
        // Two- and three-character words: the common word first, not
        // the composition of first characters and not a homophone.
        for (key, word) in [
            ("nihao", "你好"),
            ("shouji", "手机"),
            ("women", "我们"),
            ("nimen", "你们"),
            ("tamen", "他们"),
            ("jintian", "今天"),
            ("mingtian", "明天"),
            ("yinggai", "应该"),
            ("xuyao", "需要"),
            ("xiangyao", "想要"),
            ("keneng", "可能"),
            ("renwei", "认为"),
            ("feichang", "非常"),
            ("tebie", "特别"),
            ("yizhi", "一直"),
            ("yiding", "一定"),
            ("haiyou", "还有"),
            ("zheyang", "这样"),
            ("meitian", "每天"),
            ("yiqian", "以前"),
            ("qunian", "去年"),
            ("nanguo", "难过"),
            ("huijia", "回家"),
            ("chifan", "吃饭"),
            ("shuijiao", "睡觉"),
            ("shangban", "上班"),
            ("dianhua", "电话"),
            ("kuaidi", "快递"),
            ("waimai", "外卖"),
            ("ditie", "地铁"),
            ("yinhang", "银行"),
            ("chaoshi", "超市"),
            ("fangjian", "房间"),
            ("cesuo", "厕所"),
            ("sushe", "宿舍"),
            ("caidan", "菜单"),
            ("jieshou", "接受"),
            ("shishi", "事实"),
            ("shenmeshihou", "什么时候"),
            ("yuelaiyue", "越来越"),
        ] {
            assert_eq!(top(key), word, "{key}");
        }
    }

    #[test]
    fn take_candidate_at_commits_words_and_keeps_the_tail() {
        let mut py = Pinyin::new();
        py.buffer = "nihaoma".to_string();
        py.scroll = 40;
        // Candidate 1 is the prefix word 你好; `ma` stays.
        assert_eq!(py.take_candidate_at(1).as_deref(), Some("你好"));
        assert_eq!(py.buffer, "ma");
        assert_eq!(py.scroll, 0);
        // A completion takes the whole part-typed buffer.
        py.buffer = "zhongg".to_string();
        assert_eq!(py.take_candidate_at(0).as_deref(), Some("中国"));
        assert!(py.buffer.is_empty());
        assert_eq!(py.take_candidate_at(99), None);
    }

    #[test]
    fn a_digit_commits_the_first_candidate_first() {
        let mut py = Pinyin::new();
        py.enabled = true;
        for ch in "ni".chars() {
            assert_eq!(
                pinyin_key(&mut py, Cap::Char(ch), Layer::Letters),
                PinyinKey::Buffered
            );
        }
        // Typing `3` commits 你, and the `3` itself is handled as usual.
        assert_eq!(
            pinyin_key(&mut py, Cap::Char('3'), Layer::Digits),
            PinyinKey::Insert("你".to_string())
        );
        assert!(py.buffer.is_empty());
    }
}
