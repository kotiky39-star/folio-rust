pub struct Book { pub id:&'static str, pub title:&'static str, pub author:&'static str, pub year:u16, pub genre:&'static str, pub lang:&'static str, pub ru_title:&'static str, pub minutes:u32, pub chapters:usize }
pub const BOOKS: &[Book] = &[
    Book { id:"dama", title:"Дама с собачкой", author:"Антон Чехов", year:1899, genre:"Рассказ", lang:"ru", ru_title:"", minutes:29, chapters:4 },
    Book { id:"pikovaya", title:"Пиковая дама", author:"Александр Пушкин", year:1834, genre:"Повесть", lang:"ru", ru_title:"", minutes:39, chapters:7 },
    Book { id:"mumu", title:"Муму", author:"Иван Тургенев", year:1854, genre:"Рассказ", lang:"ru", ru_title:"", minutes:47, chapters:1 },
    Book { id:"nos", title:"Нос", author:"Николай Гоголь", year:1836, genre:"Повесть", lang:"ru", ru_title:"", minutes:43, chapters:3 },
    Book { id:"belie", title:"Белые ночи", author:"Фёдор Достоевский", year:1848, genre:"Повесть", lang:"ru", ru_title:"", minutes:95, chapters:7 },
    Book { id:"kashtanka", title:"Каштанка", author:"Антон Чехов", year:1887, genre:"Рассказ", lang:"ru", ru_title:"", minutes:33, chapters:7 },
    Book { id:"kavkaz", title:"Кавказский пленник", author:"Лев Толстой", year:1872, genre:"Рассказ", lang:"ru", ru_title:"", minutes:37, chapters:6 },
    Book { id:"alice", title:"Alice’s Adventures in Wonderland", author:"Lewis Carroll", year:1865, genre:"Сказка", lang:"en", ru_title:"Алиса в Стране чудес", minutes:152, chapters:12 },
    Book { id:"pride", title:"Pride and Prejudice", author:"Jane Austen", year:1813, genre:"Роман", lang:"en", ru_title:"Гордость и предубеждение", minutes:719, chapters:61 },
    Book { id:"frankenstein", title:"Frankenstein", author:"Mary Shelley", year:1818, genre:"Роман", lang:"en", ru_title:"Франкенштейн", minutes:441, chapters:28 },
    Book { id:"dracula", title:"Dracula", author:"Bram Stoker", year:1897, genre:"Роман", lang:"en", ru_title:"Дракула", minutes:947, chapters:27 },
    Book { id:"sherlock", title:"The Adventures of Sherlock Holmes", author:"Arthur Conan Doyle", year:1892, genre:"Рассказ", lang:"en", ru_title:"Приключения Шерлока Холмса", minutes:614, chapters:12 },
    Book { id:"dorian", title:"The Picture of Dorian Gray", author:"Oscar Wilde", year:1890, genre:"Роман", lang:"en", ru_title:"Портрет Дориана Грея", minutes:462, chapters:20 },
    Book { id:"treasure", title:"Treasure Island", author:"Robert Louis Stevenson", year:1883, genre:"Роман", lang:"en", ru_title:"Остров сокровищ", minutes:398, chapters:34 },
    Book { id:"gatsby", title:"The Great Gatsby", author:"F. Scott Fitzgerald", year:1925, genre:"Роман", lang:"en", ru_title:"Великий Гэтсби", minutes:283, chapters:9 },
];
