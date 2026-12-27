import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.time.*;
import java.time.format.DateTimeFormatter;
import java.time.temporal.WeekFields;
import java.util.*;
import java.util.function.Function;
import java.util.stream.*;
import java.util.zip.DeflaterOutputStream;

/**
 * Writes `names.bin`, which `locale.rs` reads: the names of eras, quarters, months, weekdays and day halves in every
 * locale of Java 25, the version in OpenSearch's image. They are those of Unicode's CLDR 47. Run it with that Java:
 *
 *     javac -d /tmp/extract Extract.java
 *     java -Djava.locale.providers=CLDR -cp /tmp/extract Extract names.bin
 *
 * The file is zlib around lines: the two-letter languages, the countries with the first day of their week (1 is
 * Monday) and the least days in the year's first week, one line for each set of names, an empty line, and then
 * `<language>[_<country>] <line of its names>`. A country is listed only where its names are not its language's. No
 * variant that a mapping can name has names of its own.
 */
public class Extract {
    /** The patterns with names, in the order `Names` in `locale.rs` expects. */
    static final List<String> PATTERNS = List.of("MMM", "MMMM", "EEE", "EEEE", "a", "GGG", "GGGG", "GGGGG", "QQQ", "QQQQ",
        "QQQQQ", "qqq", "qqqq", "qqqqq", "MMMMM", "LLL", "LLLL", "LLLLL", "EEEEE", "ccc", "cccc", "ccccc");

    /** The days or hours that each name of a letter shows, from its first. */
    static Stream<LocalDateTime> each(char letter) {
        return switch (letter) {
            case 'a' -> IntStream.of(0, 12).mapToObj(hour -> LocalDateTime.of(2024, 1, 1, hour, 0));
            case 'G' -> IntStream.of(-2024, 2024).mapToObj(year -> LocalDateTime.of(year, 1, 1, 0, 0));
            case 'Q', 'q' -> IntStream.of(1, 4, 7, 10).mapToObj(month -> LocalDateTime.of(2024, month, 1, 0, 0));
            case 'M', 'L' -> IntStream.rangeClosed(1, 12).mapToObj(month -> LocalDateTime.of(2024, month, 1, 0, 0));
            // January 1st 2024 was a Monday.
            default -> IntStream.rangeClosed(1, 7).mapToObj(day -> LocalDateTime.of(2024, 1, day, 0, 0));
        };
    }

    static String names(Locale locale) {
        return PATTERNS.stream().flatMap(pattern -> {
            DateTimeFormatter format = DateTimeFormatter.ofPattern(pattern, locale);
            return each(pattern.charAt(0)).map(format::format);
        }).collect(Collectors.joining("\t"));
    }

    public static void main(String[] args) throws IOException {
        Map<String, Integer> sets = new LinkedHashMap<>();
        List<String> locales = new ArrayList<>();
        Function<String, Integer> number = names -> sets.computeIfAbsent(names, any -> sets.size());
        String[] countries = Locale.getISOCountries();
        Stream.of(Locale.getAvailableLocales()).map(Locale::toString).filter(name -> name.matches("[a-z]+"))
            .sorted().forEach(language -> {
            int own = number.apply(names(Locale.of(language)));
            locales.add(language + " " + own);
            for (String country : countries) {
                int there = number.apply(names(Locale.of(language, country)));
                if (there != own) {
                    locales.add(language + "_" + country + " " + there);
                }
            }
        });
        String weeks = Stream.of(countries).sorted().map(country -> {
            WeekFields week = WeekFields.of(Locale.of("en", country));
            return country + week.getFirstDayOfWeek().getValue() + week.getMinimalDaysInFirstWeek();
        }).collect(Collectors.joining(" "));
        String text = String.join(" ", Locale.getISOLanguages()) + "\n" + weeks + "\n"
            + String.join("\n", sets.keySet()) + "\n\n" + String.join("\n", locales) + "\n";
        try (OutputStream out = new DeflaterOutputStream(Files.newOutputStream(Path.of(args[0])),
                new java.util.zip.Deflater(9))) {
            out.write(text.getBytes(StandardCharsets.UTF_8));
        }
    }
}
